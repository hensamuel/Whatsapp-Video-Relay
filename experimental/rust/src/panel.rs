use super::{QrCode, Arc, Mutex, AtomicI64, Ordering, control::{Control,valid_group}};
use whatsapp_rust::{Client,Jid};
use serde_json::{json,Value};
use std::{collections::BTreeMap, fmt::Write as _, time::Duration};
use tokio::{net::{TcpListener,TcpStream},io::{AsyncReadExt,AsyncWriteExt},task::JoinHandle};

const HTML: &str = include_str!("panel.html");
const CSS: &str = include_str!("../../../public/style.css");
const JS: &str = include_str!("panel.js");
struct Request { group:String,id:String,anchor_id:String,started:std::time::Instant,items:usize,received:bool,partial:bool }
#[derive(Default)]
struct Remote { request:Option<Request>,error:Option<String>,full_response:Option<String>,blocks:usize,unmatched:usize }

#[derive(Clone)]
pub struct Panel {
    control: Arc<Control>,
    tx:tokio::sync::mpsc::Sender<super::Job>,
    connected: Arc<AtomicI64>,
    client: Arc<Mutex<Option<Arc<Client>>>>,
    groups: Arc<Mutex<BTreeMap<String,String>>>,
    list_lock: Arc<tokio::sync::Mutex<()>>,
    remote: Arc<Mutex<Remote>>,
    qr: Arc<Mutex<Option<(std::time::Instant,String)>>>,
}
impl Panel {
    pub fn new(control:Arc<Control>,connected:Arc<AtomicI64>,tx:tokio::sync::mpsc::Sender<super::Job>)->Self {
        Self{control,connected,tx,client:Arc::new(Mutex::new(None)),groups:Arc::new(Mutex::new(BTreeMap::new())),list_lock:Arc::new(tokio::sync::Mutex::new(())),remote:Arc::new(Mutex::new(Remote::default())),qr:Arc::new(Mutex::new(None))}
    }
    pub fn set_client(&self,client:Option<Arc<Client>>){
        *self.client.lock().unwrap()=client;
        self.groups.lock().unwrap().clear();
        eprintln!("[Histórico] Transporte alterado; consulta reiniciada (referências persistentes preservadas)");
        *self.remote.lock().unwrap()=Remote::default();
    }


    fn remote_status(&self,group:&str,ledger:&super::Ledger)->Value{
        let remote=self.remote.lock().unwrap();
        let epoch=self.connected.load(Ordering::Acquire);
        let anchor=super::cache::oldest(ledger,group).ok().flatten().or_else(||super::recovery::anchor(ledger,group)).filter(|_|epoch!=0);
        let req=remote.request.as_ref().filter(|r|r.group==group);
        json!({"anchor":anchor.is_some(),"anchor_ts":anchor.as_ref().map(|a|a.ts),
            "waiting":req.is_some_and(|r|!r.received&&r.started.elapsed()<Duration::from_secs(120)),
            "cooldown":req.map(|r|120u64.saturating_sub(r.started.elapsed().as_secs())).unwrap_or(0),
            "received":req.is_some_and(|r|r.received),"timed_out":req.is_some_and(|r|!r.received&&r.started.elapsed()>=Duration::from_secs(120)),
            "items":req.map(|r|r.items).unwrap_or(0),"partial":req.is_some_and(|r|r.partial),"blocks":remote.blocks,"unmatched":remote.unmatched,"error":remote.error,"full_response":remote.full_response})
    }
    pub fn note_remote(&self,group:&str,session:Option<&str>,count:usize,partial:bool){
        let mut remote=self.remote.lock().unwrap();
        remote.blocks+=1;
        let matched=remote.request.as_mut().is_some_and(|r|{
            if r.group==group&&session==Some(r.id.as_str()){
                r.received=true;r.items=r.items.saturating_add(count);r.partial|=partial;true
            }else{false}
        });
        if !matched{remote.unmatched+=1;}
        eprintln!("[Histórico] Correlação do bloco: {matched}; registros={count}");
    }
    pub fn note_full_response(&self,request:Option<&str>,code:String){
        let mut remote=self.remote.lock().unwrap();
        if remote.request.as_ref().is_some_and(|r|r.anchor_id=="full"&&request==Some(r.id.as_str())){
            remote.full_response=Some(code);
        }
    }
    pub async fn automatic_history(self){
        loop{
            let panel=self.clone();
            match tokio::task::spawn_blocking(move||{
                let (group,auto,_,_)=panel.control.snapshot();
                if !group.is_empty()&&!auto&&panel.control.history_status()["checked"]!=true {
                    panel.control.check_history()?;
                }
                panel.control.restore()?;
                // A fila autorizada não vira revisão só porque o transporte
                // ainda está conectando ou sofreu uma queda temporária.
                if panel.control.snapshot().1&&panel.connected.load(Ordering::Acquire)==0{return Ok(0)}
                panel.reconcile()
            }).await{
                Ok(Ok(_))=>{},Ok(Err(e))=>eprintln!("[Cache] Falha na reconciliação: {e}"),Err(e)=>eprintln!("[Cache] Tarefa interrompida: {e}")
            }
            let _=self.request_history(true,false).await;
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    }
    fn reconcile(&self)->anyhow::Result<usize>{
        let (group,auto,generation,ledger)=self.control.snapshot();
        let epoch=self.connected.load(Ordering::Acquire);
        let client=self.client.lock().unwrap().clone();
        let authorization=client.filter(|_|auto&&epoch!=0).map(|client|super::cache::Auto{control:&self.control,client,tx:&self.tx,generation,epoch});
        if auto&&authorization.is_none(){return Ok(0)}
        if let Some(a)=authorization.as_ref(){
            let prefs=self.control.display().0;
            // Reconcile pending recent posts even when history arrived before
            // activation. Explicitly dismissed and uncertain items are excluded.
            if let Some(token)=a.control.capture_token(a.generation,super::now()){
                super::cache::reopen_recent(&ledger,token,prefs.auto_since.max(super::now()-86400))?;
            }
        }
        super::cache::reconcile(&ledger,&group,authorization)
    }
    async fn request_history(&self,automatic:bool,full:bool)->anyhow::Result<Value>{
        if !automatic{eprintln!("[Histórico] POST /api/remote-history recebido");}
        let (group,auto,_,ledger)=self.control.snapshot();
        anyhow::ensure!(!group.is_empty()&&(!full||!auto),"Selecione um grupo; pause o envio para o histórico amplo");
        let epoch=self.connected.load(Ordering::Acquire);
        anyhow::ensure!(epoch!=0,"WhatsApp desconectado");
        let client=self.client.lock().unwrap().clone().ok_or_else(||anyhow::anyhow!("Cliente indisponível"))?;
        let jid:Jid=group.parse().map_err(|_|anyhow::anyhow!("Grupo inválido"))?;
        let id=client.generate_message_id();
        let anchor={
            let mut remote=self.remote.lock().unwrap();
            anyhow::ensure!(!remote.request.as_ref().is_some_and(|r|r.started.elapsed()<Duration::from_secs(120)),"Aguarde a resposta ou o intervalo de dois minutos");
            if automatic&&remote.request.as_ref().is_some_and(|r|r.started.elapsed()<Duration::from_secs(300)){return Ok(json!({"requested":false}));}
            let anchor=if full{super::recovery::Anchor{group:group.clone(),id:"full".into(),from_me:false,ts:super::now()}}else{super::cache::oldest(&ledger,&group)?.or_else(||super::recovery::anchor(&ledger,&group)).ok_or_else(||anyhow::anyhow!("Importe o histórico local ou envie uma mensagem de referência no grupo"))?};
            if automatic&&remote.request.as_ref().is_some_and(|r|r.group==group&&r.anchor_id==anchor.id&&(r.received||r.started.elapsed()<Duration::from_secs(300))){return Ok(json!({"requested":false}));}
            remote.error=None;remote.full_response=None;
            remote.request=Some(Request{group:group.clone(),id:id.as_str().to_owned(),anchor_id:anchor.id.clone(),started:std::time::Instant::now(),items:0,received:false,partial:false});
            anchor
        };
        // A unidade do campo no protocolo é controversa: testar segundos sem
        // alterar o restante da solicitação. Milissegundos permanecem disponíveis.
        let millis=std::env::var("WVR_HISTORY_TIMESTAMP").as_deref()==Ok("ms");
        let wire_ts=if millis{anchor.ts.saturating_mul(1000)}else{anchor.ts};
        let unit=if millis{"ms"}else{"s"};
        eprintln!("[Histórico] Enviando PDO: automático={automatic}, quantidade=50, própria={}, idade={}s, unidade={unit}",anchor.from_me,super::now().saturating_sub(anchor.ts));
        let result=if full{
            eprintln!("[Histórico] Solicitando sincronização ampla dos últimos 7 dias; somente o grupo selecionado será arquivado");
            tokio::time::timeout(Duration::from_secs(12),client.request_full_history_sync_with_id(Some(super::now().saturating_sub(7*86400) as u64),Some(7),&id)).await
        }else{tokio::time::timeout(Duration::from_secs(12),client.fetch_message_history_with_id(&jid,&anchor.id,anchor.from_me,wire_ts,50,&id)).await};
        match result{
            Ok(Ok(()))=>{eprintln!("[Histórico] PDO enviado pelo transporte; aguardando bloco do celular");Ok(json!({"requested":true,"count":50}))},
            other=>{
                let mut remote=self.remote.lock().unwrap();
                if remote.request.as_ref().is_some_and(|r|r.id==id.as_str()&&!r.received){remote.request=None;}
                let msg=match other{Ok(Err(_))=>"Falha no transporte PDO",Err(_)=>"Tempo limite ao solicitar histórico",Ok(Ok(()))=>unreachable!()};
                remote.error=Some(msg.to_owned());
                eprintln!("[Histórico] {msg}");
                Err(anyhow::anyhow!("{msg}"))
            }
        }
    }
    fn retry(&self,body:&[u8])->anyhow::Result<Value>{
        let v:Value=serde_json::from_slice(body)?;
        let key=v["id"].as_str().ok_or_else(||anyhow::anyhow!("Registro inválido"))?;
        let (group,auto,generation,ledger)=self.control.snapshot();
        anyhow::ensure!(auto&&v["group"].as_str()==Some(group.as_str()),"Ative o envio no grupo correto antes de aprovar");
        let epoch=self.connected.load(Ordering::Acquire);anyhow::ensure!(epoch!=0,"WhatsApp desconectado");
        let client=self.client.lock().unwrap().clone().ok_or_else(||anyhow::anyhow!("Cliente indisponível"))?;
        let target:Jid=group.parse().map_err(|_|anyhow::anyhow!("Grupo inválido"))?;
        let q=super::recovery::quote(&ledger,key).ok_or_else(||anyhow::anyhow!("Citação original indisponível"))?;
        let quote=super::cache::quote(&ledger,&q.id,&q.link)?.unwrap_or_else(||q.context());
        let permit=self.tx.try_reserve().map_err(|_|anyhow::anyhow!("Fila cheia ou indisponível"))?;
        anyhow::ensure!(self.control.approve(generation,&ledger,&q.id),"Registro já respondido, incerto, invalidado ou autorização alterada");
        permit.send(super::Job{id:q.id,link:q.link,client,target,quote,ledger,generation,epoch});
        Ok(json!({"queued":true}))
    }
    fn dismiss(&self,body:&[u8])->anyhow::Result<Value>{
        let v:Value=serde_json::from_slice(body)?;
        let key=v["id"].as_str().ok_or_else(||anyhow::anyhow!("Registro inválido"))?;
        let answered=v["answered"].as_bool().ok_or_else(||anyhow::anyhow!("Ação inválida"))?;
        let (group,_,generation,ledger)=self.control.snapshot();
        anyhow::ensure!(!group.is_empty()&&v["group"].as_str()==Some(group.as_str()),"Grupo alterado");
        anyhow::ensure!(self.control.dismiss(generation,&ledger,key,answered),"Estado do registro mudou ou ação indisponível");
        Ok(json!({"ok":true}))
    }
    async fn list_groups(&self)->anyhow::Result<Value>{
        let _guard=self.list_lock.try_lock().map_err(|_|anyhow::anyhow!("Consulta já em andamento"))?;
        let epoch=self.connected.load(Ordering::Acquire);
        anyhow::ensure!(epoch!=0,"WhatsApp desconectado");
        let client=self.client.lock().unwrap().clone().ok_or_else(||anyhow::anyhow!("Cliente indisponível"))?;
        let list=tokio::time::timeout(Duration::from_secs(12),client.groups().list_participating()).await??;
        anyhow::ensure!(self.connected.load(Ordering::Acquire)==epoch,"Conexão alterada");
        let map:BTreeMap<String,String>=list.into_iter().filter_map(|g|{let id=g.id.to_string();valid_group(&id).then(||{let name=g.subject.unwrap_or_else(||id.clone());(id,name)})}).collect();
        let result=map.iter().map(|(id,name)|json!({"id":id,"name":name})).collect::<Vec<_>>();
        *self.groups.lock().unwrap()=map;
        Ok(json!(result))
    }
    fn settings(&self,body:&[u8])->anyhow::Result<Value>{
        let v:Value=serde_json::from_slice(body)?;
        let obj=v.as_object().ok_or_else(||anyhow::anyhow!("Configuração inválida"))?;
        anyhow::ensure!(obj.len()==1,"Envie uma configuração por vez");
        if let Some(group)=v.get("group").and_then(Value::as_str){
            anyhow::ensure!(self.connected.load(Ordering::Acquire)!=0,"WhatsApp desconectado");
            let name=self.groups.lock().unwrap().get(group).cloned().ok_or_else(||anyhow::anyhow!("Liste os grupos antes de selecionar"))?;
            let old=self.control.snapshot().0;
            self.control.select(group.to_owned(),name)?;
            if old!=group{*self.remote.lock().unwrap()=Remote::default();}
        }else if let Some(auto)=v.get("auto").and_then(Value::as_bool){
            self.control.toggle(auto,self.connected.load(Ordering::Acquire)!=0)?;
        }else{anyhow::bail!("Configuração não suportada")}
        Ok(json!({"ok":true}))
    }
    pub fn set_qr(&self, qr:&QrCode) {
        let n=qr.width();
        let mut svg=format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {0} {0}' width='280' height='280' shape-rendering='crispEdges'><path fill='white' d='M0 0H{0}V{0}H0Z'/><path fill='black' d='",n+8);
        for y in 0..n { for x in 0..n {
            if qr[(x,y)]==qrcode::Color::Dark { let _=write!(svg,"M{} {}h1v1h-1z",x+4,y+4); }
        }}
        svg.push_str("'/></svg>");
        if let Ok(mut q)=self.qr.lock(){*q=Some((std::time::Instant::now(),svg));}
    }
    pub fn clear_qr(&self){if let Ok(mut q)=self.qr.lock(){*q=None;}}
    fn qr(&self)->Option<String>{
        if self.connected.load(Ordering::Acquire)!=0{return None}
        self.qr.lock().ok()?.as_ref().filter(|(t,_)|t.elapsed()<Duration::from_secs(20)).map(|(_,s)|s.clone())
    }
    pub async fn start(self)->anyhow::Result<JoinHandle<()>>{
        let port:u16=std::env::var("WVR_PANEL_PORT").unwrap_or_else(|_|"8765".into()).parse()?;
        anyhow::ensure!(port!=0,"Porta do painel inválida");
        let listener=TcpListener::bind(("127.0.0.1",port)).await?;
        println!("Painel Rust: http://127.0.0.1:{port}");
        let permits=Arc::new(tokio::sync::Semaphore::new(8));
        Ok(tokio::spawn(async move{
            loop{
                let Ok(permit)=permits.clone().acquire_owned().await else {break};
                let (stream,_)=match listener.accept().await{Ok(s)=>s,Err(e)=>{eprintln!("[Painel] Falha ao aceitar conexão: {e}");tokio::time::sleep(Duration::from_millis(100)).await;continue}};
                let panel=self.clone();
                tokio::spawn(async move{
                    let _permit=permit;
                    match tokio::time::timeout(Duration::from_secs(30),panel.serve(stream,port)).await{Ok(Ok(()))=>{},Ok(Err(e))=>eprintln!("[Painel] Erro HTTP: {e}"),Err(_)=>eprintln!("[Painel] Tempo limite HTTP")}
                });
            }
        }))
    }
    fn state(&self)->String {
        let (prefs,auto,ledger)=self.control.display();
        let mut counts=BTreeMap::<String,usize>::new();
        let mut recent=Vec::new();
        if let Ok(entries)=std::fs::read_dir(&ledger.dir){
            for e in entries.flatten(){
                let name=e.file_name().to_string_lossy().into_owned();
                if name.len()!=64||!name.bytes().all(|b|b.is_ascii_hexdigit()){continue}
                let Ok(meta)=e.metadata() else {continue};
                if !meta.is_file()||meta.len()>32{continue}
                let Ok(state)=std::fs::read_to_string(e.path()) else {continue};
                let state=match state.as_str(){
                    "queued"=>"pending","downloading"=>"downloading","sending"=>"sending","sent"=>"sent","manual"=>"manual","failed"=>"failed","uncertain"=>"uncertain","review"=>"review","invalidated"=>"skipped","image"=>"image",_=>"review"
                };
                *counts.entry(state.into()).or_default()+=1;
                recent.push((meta.modified().ok(),name,state));
                if recent.len()>100 {recent.sort_unstable_by(|a,b|{let priority=|s:&str|matches!(s,"review"|"pending"|"failed"|"uncertain"|"downloading"|"sending");priority(b.2).cmp(&priority(a.2)).then_with(||b.0.cmp(&a.0))});recent.truncate(50);}
            }
        }
        recent.sort_unstable_by(|a,b|{let priority=|s:&str|matches!(s,"review"|"pending"|"failed"|"uncertain"|"downloading"|"sending");priority(b.2).cmp(&priority(a.2)).then_with(||b.0.cmp(&a.0))});recent.truncate(50);
        let jobs=recent.iter().map(|(time,id,state)|{
            let path=ledger.dir.join("meta").join(id);
            let meta=std::fs::metadata(&path).ok().filter(|m|m.len()<=16384).and_then(|_|std::fs::read(path).ok()).and_then(|b|serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
            json!({"id":&id[..12],"key":id,"retryable":matches!(*state,"review"|"failed")&&super::recovery::quote(&ledger,id).is_some(),"status":state,"url":meta["url"],"error":meta["error"],"ts":meta["ts"].as_i64().or_else(||time.and_then(|t|t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d|d.as_secs() as i64)),"source":meta["source"]})
        }).collect::<Vec<_>>();
        let cache=if prefs.group.is_empty(){None}else{super::cache::stats(&ledger).ok()};
        json!({"cache":cache.map(|(total,pending)|json!({"total":total,"pending":pending})),"ready":self.connected.load(Ordering::Acquire)!=0,"qr":self.qr().is_some(),"group":prefs.group,"name":prefs.name,"auto":auto,"counts":counts,"jobs":jobs,"history":self.control.history_status(),"remote":self.remote_status(&prefs.group,&ledger)}).to_string()
    }
    async fn serve(&self,mut stream:TcpStream,port:u16)->std::io::Result<()>{
        let mut buf=[0u8;8192];let mut n=0;
        let header_end=loop{
            if let Some(i)=buf[..n].windows(4).position(|w|w==b"\r\n\r\n"){break i+4}
            if n==buf.len(){return Ok(())}
            let read=stream.read(&mut buf[n..]).await?;if read==0{return Ok(())}n+=read;
        };
        let Ok(req)=std::str::from_utf8(&buf[..header_end]) else {return Ok(())};
        let mut lines=req.split("\r\n");
        let first=lines.next().unwrap_or("");
        let mut parts=first.split_whitespace();
        let method=parts.next().unwrap_or("").to_owned();let path=parts.next().unwrap_or("").to_owned();
        if parts.next()!=Some("HTTP/1.1"){return Ok(())}
        let headers=lines.filter_map(|s|s.split_once(':')).map(|(k,v)|(k.to_ascii_lowercase(),v.trim().to_owned())).collect::<Vec<_>>();
        let get=|key:&str|headers.iter().find(|(k,_)|k==key).map(|(_,v)|v.as_str()).unwrap_or("");
        let host=format!("127.0.0.1:{port}");let localhost=format!("localhost:{port}");
        let valid=headers.iter().filter(|(k,_)|k=="host").count()==1&&(get("host")==host||get("host")==localhost);
        let origin=format!("http://{}",get("host"));
        let write_ok=get("origin")==origin&&get("x-wvr-action")=="1"&&get("content-type")=="application/json"&&!headers.iter().any(|(k,_)|k=="transfer-encoding")&&headers.iter().filter(|(k,_)|k=="content-length").count()==1;
        let path=if method=="GET"{path.split('?').next().unwrap_or("").to_owned()}else{path};
        let (status,mime,body)=if !valid{("403 Forbidden","text/plain","Acesso local apenas".into())}else{match (method.as_str(),path.as_str()){
            ("GET","/")=>("200 OK","text/html; charset=utf-8",HTML.into()),
            ("GET","/style.css")=>("200 OK","text/css; charset=utf-8",CSS.into()),
            ("GET","/app.js")=>("200 OK","text/javascript; charset=utf-8",JS.into()),
            ("GET","/api/state")=>{let panel=self.clone();match tokio::task::spawn_blocking(move||panel.state()).await{Ok(s)=>("200 OK","application/json",s),Err(_)=>("500 Internal Server Error","application/json",json!({"error":"Falha ao ler estado"}).to_string())}},
            ("GET","/qr.svg")=>match self.qr(){Some(s)=>("200 OK","image/svg+xml",s),None=>("404 Not Found","text/plain",String::new())},
            ("POST","/api/groups" | "/api/settings" | "/api/history" | "/api/remote-history" | "/api/full-history" | "/api/retry" | "/api/dismiss") if write_ok=>{
                let Ok(len)=get("content-length").parse::<usize>() else {return Ok(())};
                if len>4096||header_end+len>buf.len(){return Ok(())}
                while n<header_end+len {let read=stream.read(&mut buf[n..header_end+len]).await?;if read==0{return Ok(())}n+=read;}
                let result=if path=="/api/groups"{self.list_groups().await}else if path=="/api/remote-history"||path=="/api/full-history"{{let result=self.request_history(false,path=="/api/full-history").await;if let Err(e)=&result{eprintln!("[Histórico] Consulta rejeitada: {e}");}result}}else if path=="/api/dismiss"{self.dismiss(&buf[header_end..header_end+len])}else if path=="/api/retry"{self.retry(&buf[header_end..header_end+len])}else if path=="/api/history"{let control=self.control.clone();match tokio::task::spawn_blocking(move||control.check_history()).await{Ok(r)=>r,Err(e)=>Err(e.into())}}else{self.settings(&buf[header_end..header_end+len])};
                match result {Ok(v)=>("200 OK","application/json",v.to_string()),Err(e)=>("400 Bad Request","application/json",json!({"error":e.to_string()}).to_string())}
            },
            ("POST",_)=>("403 Forbidden","application/json",json!({"error":"Origem ou requisição inválida"}).to_string()),
            _=>("404 Not Found","text/plain","Não encontrado".into())
        }};
        let head=format!("HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'self'; frame-ancestors 'none'; base-uri 'none'\r\n\r\n",body.len());
        stream.write_all(head.as_bytes()).await?;stream.write_all(body.as_bytes()).await
    }
}
