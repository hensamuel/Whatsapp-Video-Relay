mod panel;
mod control;
mod history;
mod diagnostics;
mod recovery;
mod cache;
use anyhow::{Context, Result, ensure};
use fs2::FileExt;
use qrcode::{QrCode, render::unicode};
use sha2::{Digest, Sha256};
use std::{env, fs, io::Write, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicI64, Ordering}}, time::{Duration, SystemTime, UNIX_EPOCH}};
use tokio::sync::mpsc;
use url::Url;
use whatsapp_rust::{download::MediaType, prelude::*};

fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64 }
fn hash(id: &str) -> String { format!("{:x}", Sha256::digest(id.as_bytes())) }
fn extract_links(text: &str) -> Vec<String> {
    let mut found = Vec::<String>::new();
    for word in text.split_whitespace() {
        let word = word.trim_matches(|c| "<>\"'()[]{}.,!?;".contains(c));
        let Ok(u) = Url::parse(word) else { continue };
        if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some() || u.port().is_some() { continue }
        let Some(host) = u.host_str() else { continue };
        if !["facebook.com","fb.watch","fb.com","instagram.com","instagr.am","threads.net","threads.com","tiktok.com"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}"))) { continue }
        if !found.iter().any(|s|s==word){found.push(word.to_owned());}
    }
    found
}
fn single_link(text:&str)->Option<String>{let mut links=extract_links(text);if links.len()==1{links.pop()}else{None}}
struct Ledger { dir: PathBuf, lock: Arc<Mutex<()>> }
impl Ledger {
    fn path(&self, id: &str) -> PathBuf { self.dir.join(hash(id)) }
    fn reserve(&self, id: &str) -> bool {
        let Ok(_guard) = self.lock.lock() else { return false };
        let Ok(mut f) = fs::OpenOptions::new().write(true).create_new(true).open(self.path(id)) else { return false };
        f.write_all(b"queued").and_then(|_| f.sync_all()).is_ok()
    }
    fn metadata(&self,id:&str,link:&str,error:&str)->Result<()> {
        let dir=self.dir.join("meta");
        fs::create_dir_all(&dir)?;
        let mut tmp=tempfile::NamedTempFile::new_in(&dir)?;
        serde_json::to_writer(tmp.as_file_mut(),&serde_json::json!({"url":link,"error":error}))?;
        tmp.as_file().sync_all()?;
        tmp.persist(dir.join(hash(id)))?;
        Ok(())
    }


    fn write(&self, id: &str, state: &str) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        tmp.write_all(state.as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist(self.path(id))?;
        Ok(())
    }
    #[cfg(test)]
    fn update(&self, id: &str, state: &str) -> Result<()> {
        let _guard = self.lock.lock().map_err(|_| anyhow::anyhow!("Fila indisponível"))?;
        self.write(id,state)
    }
    fn transition(&self, id: &str, old: &str, next: &str) -> bool {
        let Ok(_guard) = self.lock.lock() else { return false };
        fs::read_to_string(self.path(id)).is_ok_and(|s| s == old) && self.write(id,next).is_ok()
    }
}
struct Job { id: String, link: String, client: Arc<Client>, target:Jid, quote:wa::ContextInfo, ledger: Arc<Ledger>, generation:u64, epoch:i64 }

async fn prepare(job: &Job, script: &Path) -> Result<Option<wa::Message>> {
    let dir = tempfile::tempdir()?;
    let ok = tokio::process::Command::new(script).arg(&job.link).arg(dir.path())
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .kill_on_drop(true).status().await?.success();
    if !ok{
        let fallback=script.with_file_name("media-photo.sh");
        let result=tokio::process::Command::new("bash").arg(fallback).arg(&job.link).arg(dir.path())
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .kill_on_drop(true).status().await?;
        if result.code()==Some(20){return Ok(None)}
        if !result.success(){
        let stage=tokio::fs::read_to_string(dir.path().join("stage")).await.unwrap_or_default();
        let stage=match stage.trim(){"download"=>"download do vídeo","cookies"=>"download com cookies","probe"=>"análise do vídeo","convert"=>"conversão do vídeo",_=>"preparação do vídeo"};
        anyhow::bail!("Falha na etapa: {stage}");
        }
    }
    let file = dir.path().join("video.mp4");
    let len = tokio::fs::metadata(&file).await?.len();
    ensure!((1..=15728640).contains(&len), "Limite de vídeo excedido");
    let data = tokio::fs::read(file).await?;
    let upload = job.client.upload(data, MediaType::Video, Default::default()).await?;
    let mut video = wa::message::VideoMessage::default();
    video.url = Some(upload.url);
    video.direct_path = Some(upload.direct_path);
    video.media_key = Some(upload.media_key.to_vec());
    video.file_sha256 = Some(upload.file_sha256.to_vec());
    video.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
    video.file_length = Some(upload.file_length);
    video.mimetype = Some("video/mp4".to_owned());
    video.context_info = MessageField::some(job.quote.clone());
    let mut message = wa::Message::default();
    message.video_message = MessageField::some(video);
    Ok(Some(message))
}

async fn worker(mut rx: mpsc::Receiver<Job>, control: Arc<control::Control>, script: PathBuf, connected: Arc<AtomicI64>) {
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    tick.tick().await;
    loop {
        tick.tick().await;
        for _ in 0..rx.len() {
            let Ok(job)=rx.try_recv() else {break};
            let ledger=&job.ledger;
            let authorized=|| control.authorized(job.generation) && connected.load(Ordering::Acquire)==job.epoch;
            if !authorized() {
                if ledger.transition(&job.id,"queued","review"){let _=ledger.metadata(&job.id,&job.link,"Autorização ou conexão mudou; confira a mensagem manualmente.");}
                continue
            }
            if !ledger.transition(&job.id,"queued","downloading"){continue}
            match prepare(&job,&script).await {
                Ok(None) => {if ledger.transition(&job.id,"downloading","image"){let _=ledger.metadata(&job.id,&job.link,"Post de imagem: não foi possível obter imagem e música juntas.");} }
                Ok(Some(message)) => {
                    if !cache::validate(ledger,&job.id,&job.link).unwrap_or(false){
                        if ledger.transition(&job.id,"downloading","review"){let _=ledger.metadata(&job.id,&job.link,"Verificação do cache bloqueou o envio: resposta, alteração ou falha de leitura.");}
                        continue
                    }
                    // Lineariza a autorização com a pausa. Um envio já iniciado pode terminar.
                    if !control.begin_send(job.generation,&connected,job.epoch,ledger,&job.id) {
                        if ledger.transition(&job.id,"downloading","review"){let _=ledger.metadata(&job.id,&job.link,"Envio pausado ou conexão alterada.");}
                        continue
                    }
                    match job.client.send_message(job.target.clone(),message).await {
                        Ok(_) => {ledger.transition(&job.id,"sending","sent"); println!("Vídeo enviado com citação");}
                        Err(_) => {if ledger.transition(&job.id,"sending","uncertain"){let _=ledger.metadata(&job.id,&job.link,"Falha ou confirmação de envio ausente; confira no WhatsApp.");} }
                    }
                }
                Err(e) => {if ledger.transition(&job.id,"downloading","failed"){let _=ledger.metadata(&job.id,&job.link,&format!("Falha na preparação: {}", e.root_cause()));} }
            }
        }
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<()> {
    diagnostics::init();
    // O launcher estabelece umask 077; mantenha as sessões privadas.
    let base = if let Some(p) = env::var_os("WVR_NATIVE_DATA") { PathBuf::from(p) } else {
        let root = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(||env::var_os("HOME").map(|h|PathBuf::from(h).join(".config"))).context("HOME indisponível")?;
        root.join("wvr-native-rust")
    };
    fs::create_dir_all(&base)?;
    let lock = fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(base.join("lock"))?;
    FileExt::try_lock_exclusive(&lock).context("Instância Rust já em execução")?;
    let control=Arc::new(control::Control::open(&base)?);
    // Importar antes de iniciar o transporte evita perder a primeira entrega.
    if !control.snapshot().0.is_empty(){
        if let Err(e)=control.check_history(){eprintln!("[Histórico] Verificação inicial falhou; envio permanece bloqueado: {e}");}
        control.restore()?;
    }
    let script = fs::canonicalize(env::var_os("WVR_MEDIA_SCRIPT").map(PathBuf::from).unwrap_or_else(||PathBuf::from("../shared/media.sh")))?;
    let (tx,rx) = mpsc::channel::<Job>(32);
    let connected = Arc::new(AtomicI64::new(0));
    let panel = panel::Panel::new(control.clone(), connected.clone(),tx.clone());
    let panel_task = panel.clone().start().await?;
    let sync_task=tokio::spawn(panel.clone().automatic_history());
    let store = SqliteStore::open(base.join("session.sqlite").to_str().context("Caminho inválido")?).await?;
    let capture=cache::Capture{control:control.clone()};
    let bot = Bot::builder().with_backend(store)
        .with_inbound_durability_hook(capture.clone())
        .with_history_sync_capture_hook(capture)
        .on_qr_code({
            let panel=panel.clone();
            move |code,_| { let panel=panel.clone(); async move {
                if let Ok(qr) = QrCode::new(code.as_bytes()) {
                    panel.set_qr(&qr);
                    println!("{}",qr.render::<unicode::Dense1x2>().build());
                }
            }}
        })
        .on_connected({
            let connected = connected.clone(); let panel=panel.clone();
            move |client| { let connected=connected.clone(); let panel=panel.clone(); async move { panel.set_client(Some(client)); connected.store(now(),Ordering::Release); panel.clear_qr(); println!("Conectado (Rust)"); } }
        })
        .on_event_for(&[EventKind::Disconnected], {
            let connected=connected.clone(); let panel=panel.clone();
            move |_,_| { let connected=connected.clone(); let panel=panel.clone(); async move { connected.store(0,Ordering::Release); panel.set_client(None); eprintln!("Desconectado"); } }
        })
        .on_logged_out({
            let connected = connected.clone(); let panel=panel.clone();
            move |_| { let connected=connected.clone(); let panel=panel.clone(); async move { connected.store(0,Ordering::Release); panel.set_client(None); eprintln!("Sessão encerrada"); } }
        })
        .on_event_for(&[EventKind::OfflineSyncPreview,EventKind::OfflineSyncCompleted,EventKind::OfflineSyncInterrupted],{
            move |event,_| async move{
                match event.as_ref(){
                    Event::OfflineSyncPreview(e)=>eprintln!("[Offline] Fila anunciada pelo servidor: total={}, mensagens={}",e.total,e.messages),
                    Event::OfflineSyncCompleted(e)=>eprintln!("[Offline] Entrega concluída: total={}",e.count),
                    Event::OfflineSyncInterrupted(e)=>eprintln!("[Offline] Entrega interrompida: {}/{}",e.delivered,e.total),
                    _=>{}
                }
            }
        })
        .on_event_for(&[EventKind::FullHistorySyncOnDemandResponse],{
            let panel=panel.clone();
            move |event,_|{let panel=panel.clone();async move{
                if let Event::FullHistorySyncOnDemandResponse(response)=event.as_ref(){
                    let code=format!("{:?}",response.response_code);
                    eprintln!("[Histórico] Resposta ao pedido amplo: {code}");
                    panel.note_full_response(response.request_id.as_deref().or(response.stanza_id.as_deref()),code);
                }
            }}
        })
        .on_event_for(&[EventKind::HistorySync],{
            let control=control.clone();let panel=panel.clone();
            move |event,_| {let control=control.clone();let panel=panel.clone();async move{
                if let Event::HistorySync(sync)=event.as_ref(){
                    eprintln!("[Histórico] Evento recebido: tipo={}, sessão presente={}",sync.sync_type(),sync.peer_data_request_session_id().is_some());
                    let (group,_,_,ledger)=control.snapshot();
                    if group.is_empty(){return}
                    let mut stream=sync.stream();
                    let mut count=0usize;let mut partial=false;let mut conversations=0usize;let mut matched=0usize;let mut messages=0usize;
                    loop{
                        match stream.next_conversation(){
                            Ok(Some(conv))=>{conversations+=1;if conv.id.as_str()==group{matched+=1;messages+=conv.messages.len();match cache::capture_conversation(&ledger,&group,&conv){Ok(n)=>count+=n,Err(e)=>{partial=true;eprintln!("Falha no histórico sincronizado: {e}")}}}}
                            Ok(None)=>break,
                            Err(e)=>{partial=true;eprintln!("Histórico parcial: {e}");break}
                        }
                    }
                    eprintln!("[Histórico] Bloco processado: conversas={conversations}, grupo={matched}, mensagens={messages}, registros={count}, parcial={partial}");
                    control.note_sync(&group,count);
                    panel.note_remote(&group,sync.peer_data_request_session_id(),count,partial);
                }
            }}
        })
        .build().await?;
    println!("Modo envio: {}; ciclo local: 60s",control.snapshot().1);
    let worker=tokio::spawn(worker(rx,control,script,connected.clone()));
    let mut handle=bot.spawn();
    tokio::select! {
        _ = &mut handle => {}
        _ = shutdown_signal() => { connected.store(0,Ordering::Release); worker.abort(); let _=handle.shutdown().await; }
    }
    worker.abort();
    panel_task.abort();
    sync_task.abort();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn links() {
        assert_eq!(single_link("https://fb.watch/a").as_deref(),Some("https://fb.watch/a"));
        assert!(single_link("https://instagram.com.evil/a").is_none());
        assert!(single_link("https://fb.watch/a https://tiktok.com/b").is_none());
    }
    #[test] fn ledger() {
        let dir=tempfile::tempdir().unwrap();
        let l=Ledger{dir:dir.path().to_owned(),lock:Arc::new(Mutex::new(()))};
        assert!(l.reserve("abc"));assert!(!l.reserve("abc"));
        assert!(l.transition("abc","queued","sending"));
        l.update("abc","manual").unwrap();
        assert!(!l.transition("abc","sending","sent"));assert!(!l.reserve("abc"));
    }
}
