mod panel;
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
fn single_link(text: &str) -> Option<String> {
    let mut found = None::<String>;
    for word in text.split_whitespace() {
        let word = word.trim_matches(|c| "<>\"'()[]{}.,!?;".contains(c));
        let Ok(u) = Url::parse(word) else { continue };
        if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some() || u.port().is_some() { continue }
        let Some(host) = u.host_str() else { continue };
        if !["facebook.com","fb.watch","fb.com","instagram.com","instagr.am","threads.net","threads.com","tiktok.com"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}"))) { continue }
        if found.as_deref().is_some_and(|s| s != word) { return None }
        found = Some(word.to_owned());
    }
    found
}
struct Ledger { dir: PathBuf, lock: Mutex<()> }
impl Ledger {
    fn path(&self, id: &str) -> PathBuf { self.dir.join(hash(id)) }
    fn reserve(&self, id: &str) -> bool {
        let Ok(_guard) = self.lock.lock() else { return false };
        let Ok(mut f) = fs::OpenOptions::new().write(true).create_new(true).open(self.path(id)) else { return false };
        f.write_all(b"queued").and_then(|_| f.sync_all()).is_ok()
    }
    fn write(&self, id: &str, state: &str) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        tmp.write_all(state.as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist(self.path(id))?;
        Ok(())
    }
    fn update(&self, id: &str, state: &str) -> Result<()> {
        let _guard = self.lock.lock().map_err(|_| anyhow::anyhow!("Fila indisponível"))?;
        self.write(id,state)
    }
    fn transition(&self, id: &str, old: &str, next: &str) -> bool {
        let Ok(_guard) = self.lock.lock() else { return false };
        fs::read_to_string(self.path(id)).is_ok_and(|s| s == old) && self.write(id,next).is_ok()
    }
}
struct Job { id: String, link: String, context: MessageContext }

async fn prepare(job: &Job, script: &Path) -> Result<wa::Message> {
    let dir = tempfile::tempdir()?;
    let ok = tokio::process::Command::new(script).arg(&job.link).arg(dir.path())
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .kill_on_drop(true).status().await?.success();
    ensure!(ok, "Falha no download/conversão");
    let file = dir.path().join("video.mp4");
    let len = tokio::fs::metadata(&file).await?.len();
    ensure!((1..=15728640).contains(&len), "Limite de vídeo excedido");
    let data = tokio::fs::read(file).await?;
    let upload = job.context.client.upload(data, MediaType::Video, Default::default()).await?;
    let mut video = wa::message::VideoMessage::default();
    video.url = Some(upload.url);
    video.direct_path = Some(upload.direct_path);
    video.media_key = Some(upload.media_key.to_vec());
    video.file_sha256 = Some(upload.file_sha256.to_vec());
    video.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
    video.file_length = Some(upload.file_length);
    video.mimetype = Some("video/mp4".to_owned());
    video.context_info = MessageField::some(job.context.build_quote_context());
    let mut message = wa::Message::default();
    message.video_message = MessageField::some(video);
    Ok(message)
}

async fn worker(mut rx: mpsc::Receiver<Job>, ledger: Arc<Ledger>, script: PathBuf, connected: Arc<AtomicI64>) {
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    tick.tick().await;
    loop {
        tick.tick().await;
        let n = rx.len();
        for _ in 0..n {
            let Ok(job) = rx.try_recv() else { break };
            if !ledger.transition(&job.id,"queued","downloading") { continue }
            let epoch = connected.load(Ordering::Acquire);
            if epoch == 0 { ledger.transition(&job.id,"downloading","failed"); continue }
            match prepare(&job,&script).await {
                Ok(message) if connected.load(Ordering::Acquire) == epoch => {
                    if !ledger.transition(&job.id,"downloading","sending") { continue }
                    match job.context.send_message(message).await {
                        Ok(_) => { ledger.transition(&job.id,"sending","sent"); println!("Vídeo enviado com citação"); }
                        Err(_) => { ledger.transition(&job.id,"sending","uncertain"); eprintln!("Envio incerto; conferir manualmente"); }
                    }
                }
                _ => { ledger.transition(&job.id,"downloading","failed"); eprintln!("Falha na preparação"); }
            }
        }
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<()> {
    // O launcher estabelece umask 077; mantenha as sessões privadas.
    let base = if let Some(p) = env::var_os("WVR_NATIVE_DATA") { PathBuf::from(p) } else {
        let root = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(||env::var_os("HOME").map(|h|PathBuf::from(h).join(".config"))).context("HOME indisponível")?;
        root.join("wvr-native-rust")
    };
    fs::create_dir_all(&base)?;
    let lock = fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(base.join("lock"))?;
    FileExt::try_lock_exclusive(&lock).context("Instância Rust já em execução")?;
    let group = env::var("WVR_GROUP").unwrap_or_default();
    let send = env::var("WVR_SEND").as_deref() == Ok("1");
    ensure!(!send || !group.is_empty(), "Defina WVR_GROUP antes de habilitar envio");
    if !group.is_empty() {
        let (local,server) = group.split_once('@').context("JID inválido")?;
        ensure!(server == "g.us" && !local.is_empty() && local.bytes().all(|b| b.is_ascii_digit() || b == b'-'), "Grupo inválido");
        let _: Jid = group.parse().map_err(|_| anyhow::anyhow!("JID inválido"))?;
    }
    let dir = base.join("jobs").join(hash(&group));
    fs::create_dir_all(&dir)?;
    let ledger = Arc::new(Ledger{dir,lock:Mutex::new(())});
    let script = fs::canonicalize(env::var_os("WVR_MEDIA_SCRIPT").map(PathBuf::from).unwrap_or_else(||PathBuf::from("../shared/media.sh")))?;
    let (tx,rx) = mpsc::channel::<Job>(32);
    let connected = Arc::new(AtomicI64::new(0));
    let panel = panel::Panel::new(ledger.clone(), connected.clone(), group.clone(), send);
    let panel_task = panel.clone().start().await?;
    let store = SqliteStore::open(base.join("session.sqlite").to_str().context("Caminho inválido")?).await?;
    let bot = Bot::builder().with_backend(store)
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
            move |_| { let connected=connected.clone(); let panel=panel.clone(); async move { connected.store(now(),Ordering::Release); panel.clear_qr(); println!("Conectado (Rust)"); } }
        })
        .on_event_for(&[EventKind::Disconnected], {
            let connected=connected.clone();
            move |_,_| { let connected=connected.clone(); async move { connected.store(0,Ordering::Release); eprintln!("Desconectado"); } }
        })
        .on_logged_out({
            let connected = connected.clone();
            move |_| { let connected=connected.clone(); async move { connected.store(0,Ordering::Release); eprintln!("Sessão encerrada"); } }
        })
        .on_message({
            let connected=connected.clone(); let ledger=ledger.clone();
            move |ctx| {
                let group=group.clone(); let tx=tx.clone(); let ledger=ledger.clone(); let connected=connected.clone();
                async move {
                    let s=&ctx.info.source;
                    if !s.is_group { return }
                    let chat=s.chat.to_string();
                    if group.is_empty() { println!("Grupo observado: {chat}"); return }
                    if chat != group { return }
                    if s.is_from_me {
                        if let Some(c)=ctx.message.video_message.as_option().and_then(|v|v.context_info.as_option()) {
                            if let Some(id)=c.stanza_id.as_deref() {
                                if !id.is_empty() && c.remote_jid.as_deref().is_none_or(|j|j.is_empty()||j==group) { let _=ledger.update(id,"manual"); }
                            }
                        }
                        return
                    }
                    if let Some(p)=ctx.message.protocol_message.as_option() {
                        if let Some(id)=p.key.as_option().and_then(|k|k.id.as_deref()) { let _=ledger.update(id,"invalidated"); }
                        return
                    }
                    let epoch=connected.load(Ordering::Acquire);
                    if !send || epoch==0 || ctx.info.timestamp.as_secs()<=epoch { return }
                    let sender=s.sender.to_string();
                    if !(sender.ends_with("@lid")||sender.ends_with("@s.whatsapp.net")) { return }
                    let Some(link)=ctx.message.text_content().and_then(single_link) else {return};
                    let id=ctx.info.id.as_str().to_owned();
                    if id.is_empty() || !ledger.reserve(&id) { return }
                    if tx.try_send(Job{id:id.clone(),link,context:ctx}).is_err() { let _=ledger.update(&id,"review"); }
                }
            }
        }).build().await?;
    println!("Modo envio: {send}; ciclo local: 60s");
    let worker=tokio::spawn(worker(rx,ledger,script,connected.clone()));
    let mut handle=bot.spawn();
    tokio::select! {
        _ = &mut handle => {}
        _ = shutdown_signal() => { connected.store(0,Ordering::Release); worker.abort(); let _=handle.shutdown().await; }
    }
    worker.abort();
    panel_task.abort();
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
        let l=Ledger{dir:dir.path().to_owned(),lock:Mutex::new(())};
        assert!(l.reserve("abc"));assert!(!l.reserve("abc"));
        assert!(l.transition("abc","queued","sending"));
        l.update("abc","manual").unwrap();
        assert!(!l.transition("abc","sending","sent"));assert!(!l.reserve("abc"));
    }
}
