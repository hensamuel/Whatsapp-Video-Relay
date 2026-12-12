use super::{Ledger,hash,single_link,wa,MessageExt};
use anyhow::{Context,Result,ensure};
use diesel::{Connection,RunQueryDsl,SqliteConnection,sql_query,sql_types::{Text,BigInt}};
use serde_json::{Value,json};
use std::{path::{Path,PathBuf},fs,env};

#[derive(diesel::QueryableByName)]
struct OldJob {
    #[diesel(sql_type=Text)] id:String,
    #[diesel(sql_type=Text)] url:String,
    #[diesel(sql_type=Text)] status:String,
    #[diesel(sql_type=Text)] error:String,
    #[diesel(sql_type=BigInt)] ts:i64,
}
#[derive(diesel::QueryableByName)]
struct OldReply { #[diesel(sql_type=Text)] original:String }
#[derive(diesel::QueryableByName)]
struct OldHistory { #[diesel(sql_type=Text)] payload:String, #[diesel(sql_type=BigInt)] ts:i64 }
#[derive(diesel::QueryableByName)]
struct Table { #[diesel(sql_type=Text)] name:String }

pub fn legacy_path()->Option<PathBuf>{
    if let Some(p)=env::var_os("HVR_DATA"){return Some(PathBuf::from(p).join("relay.sqlite"))}
    let root=env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(||env::var_os("HOME").map(|h|PathBuf::from(h).join(".local/share")))?;
    Some(root.join("hs-video-relay").join("relay.sqlite"))
}
fn valid_id(id:&str)->bool{!id.is_empty()&&id.len()<=128&&id.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-')}
fn wire_id<'a>(chat:&str,id:&'a str)->Option<&'a str>{
    let tail=id.strip_prefix(&format!("false_{chat}_"))?;
    let (raw,participant)=tail.split_once('_').map_or((tail,None),|(a,b)|(a,Some(b)));
    if !valid_id(raw){return None}
    if participant.is_some_and(|p|p.contains('_')||!["@lid","@c.us","@s.whatsapp.net"].iter().any(|s|p.ends_with(s))){return None}
    Some(raw)
}
fn mapped(status:&str)->&'static str{
    match status{
        "sent"=>"sent","manual"=>"manual","uncertain"|"sending"=>"uncertain",
        "failed"=>"failed","skipped"|"invalidated"=>"invalidated",_=>"review"
    }
}
// O arquivo original continua intacto. Estados conclusivos jamais são rebaixados.
fn merge(ledger:&Ledger,id:&str,status:&str,url:Option<&str>,error:&str,ts:Option<i64>,source:&str)->Result<bool>{
    ensure!(valid_id(id),"ID de mensagem inválido");
    let _g=ledger.lock.lock().map_err(|_|anyhow::anyhow!("Histórico indisponível"))?;
    let old=match fs::read_to_string(ledger.path(id)){
        Ok(s)=>s,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>String::new(),Err(e)=>return Err(e.into())
    };
    let final_old=matches!(old.as_str(),"sent"|"manual"|"invalidated");
    let next=if final_old{old.as_str()}else if matches!(status,"sent"|"manual"|"invalidated"){status}
        else if old.is_empty(){status}else if old=="uncertain"||old=="sending"{"uncertain"}else if status=="uncertain"{"uncertain"}else{old.as_str()};
    if next!=old{ledger.write(id,next)?;}
    if let Some(url)=url.filter(|u|u.len()<=4096&&single_link(u).as_deref()==Some(*u)){
        let dir=ledger.dir.join("meta");fs::create_dir_all(&dir)?;
        let path=dir.join(hash(id));
        let mut meta=fs::read(&path).ok().and_then(|b|serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object).unwrap_or_else(||json!({}));
        if meta["url"].as_str().is_none_or(str::is_empty){meta["url"]=json!(url);}
        if !final_old && (old.is_empty()||next!=old){meta["error"]=json!(error);}
        if meta["ts"].is_null(){meta["ts"]=json!(ts);}
        if meta["source"].is_null(){meta["source"]=json!(source);}
        let mut tmp=tempfile::NamedTempFile::new_in(&dir)?;
        serde_json::to_writer(tmp.as_file_mut(),&meta)?;tmp.as_file().sync_all()?;tmp.persist(path)?;
    }
    Ok(old.is_empty()||next!=old)
}

#[derive(Default,serde::Serialize)]
pub struct Report {pub available:bool,pub jobs:usize,pub replies:usize,pub cached:usize}
pub fn import(ledger:&Ledger,chat:&str,path:Option<&Path>)->Result<Report>{
    let Some(path)=path else {return Ok(Report::default())};
    match fs::metadata(path){Ok(m)=>ensure!(m.is_file(),"Banco anterior não é um arquivo"),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(Report::default()),Err(e)=>return Err(e.into())}
    let full=fs::canonicalize(path)?;
    let mut uri=url::Url::from_file_path(&full).map_err(|_|anyhow::anyhow!("Caminho SQLite inválido"))?;
    uri.set_query(Some("mode=ro"));
    let mut db=SqliteConnection::establish(uri.as_str()).context("Não foi possível abrir o banco anterior em modo leitura")?;
    sql_query("PRAGMA query_only=ON").execute(&mut db)?;
    sql_query("PRAGMA busy_timeout=5000").execute(&mut db)?;
    db.transaction::<Report,anyhow::Error,_>(|db|{
        let mut report=Report{available:true,..Default::default()};
        // Paginação limita a memória; não há processo auxiliar nem cópia do banco.
        let mut offset=0i64;
        loop{
            let rows=sql_query("SELECT id,url,status,coalesce(error,'') AS error,ts FROM jobs WHERE chat=? ORDER BY id LIMIT 128 OFFSET ?")
                .bind::<Text,_>(chat).bind::<BigInt,_>(offset).load::<OldJob>(db)?;
            if rows.is_empty(){break}offset+=rows.len() as i64;
            for row in rows{
                if row.id.starts_with("true_"){continue}
                let id=wire_id(chat,&row.id).context("ID legado não reconhecido; importação bloqueada para revisão")?;
                let state=mapped(&row.status);
                let error=if state=="review"{"Histórico anterior sem confirmação de envio; confira no WhatsApp."}else if state=="uncertain"{"Envio anterior incerto; confira no WhatsApp."}else{&row.error};
                merge(ledger,id,state,Some(&row.url),error,Some(row.ts),"Baileys / Chromium")?;
                report.jobs+=1;
            }
        }
        offset=0;
        loop{
            let rows=sql_query("SELECT original FROM replies WHERE chat=? ORDER BY original LIMIT 128 OFFSET ?")
                .bind::<Text,_>(chat).bind::<BigInt,_>(offset).load::<OldReply>(db)?;
            if rows.is_empty(){break}offset+=rows.len() as i64;
            for row in rows{
                if row.original.starts_with("true_"){continue}
                let id=wire_id(chat,&row.original).context("Resposta legada com ID não reconhecido")?;
                merge(ledger,id,"manual",None,"",None,"Baileys / Chromium")?;
                report.replies+=1;
            }
        }
        let tables=sql_query("SELECT name FROM sqlite_master WHERE type='table' AND name='baileys_history'").load::<Table>(db)?;
        if tables.iter().any(|t|t.name=="baileys_history"){
            offset=0;
            let mut newest:Option<super::recovery::Anchor>=None;
            loop{
                let rows=sql_query("SELECT payload,ts FROM baileys_history WHERE chat=? ORDER BY id LIMIT 16 OFFSET ?")
                    .bind::<Text,_>(chat).bind::<BigInt,_>(offset).load::<OldHistory>(db)?;
                if rows.is_empty(){break}offset+=rows.len() as i64;
                for row in rows{
                    let v:Value=serde_json::from_str(&row.payload)?;
                    if cached(ledger,chat,&v)?{report.cached+=1;}
                    let k=&v["key"];
                    if k["remoteJid"].as_str()==Some(chat)&&v["message"].is_object()&&v["message"]["protocolMessage"].is_null()&&row.ts>0&&row.ts<=super::now()+300{
                        if let (Some(id),Some(from_me))=(k["id"].as_str().filter(|s|valid_id(s)),k["fromMe"].as_bool()){
                            if newest.as_ref().is_none_or(|a|row.ts>a.ts){newest=Some(super::recovery::Anchor{group:chat.into(),id:id.into(),from_me,ts:row.ts});}
                        }
                    }
                }
            }
            if let Some(a)=newest{super::recovery::save_anchor(ledger,&a)?;}
        }
        Ok(report)
    })
}
fn cached(ledger:&Ledger,chat:&str,v:&Value)->Result<bool>{
    let key=&v["key"];
    if key["remoteJid"].as_str()!=Some(chat){return Ok(false)}
    let Some(id)=key["id"].as_str().filter(|s|valid_id(s)) else{return Ok(false)};
    let mut m=&v["message"];
    for _ in 0..8{
        let Some(next)=["ephemeralMessage","viewOnceMessage","viewOnceMessageV2","viewOnceMessageV2Extension","documentWithCaptionMessage"].iter().find_map(|k|m.get(*k).and_then(|x|x.get("message"))) else{break};m=next;
    }
    let ts=v["messageTimestamp"].as_i64();
    match key["fromMe"].as_bool(){
        Some(true)=>{
            let media=m.get("videoMessage").or_else(||m.get("documentMessage").filter(|d|d["mimetype"].as_str().is_some_and(|s|s.starts_with("video/"))));
            if let Some(ctx)=media.and_then(|v|v.get("contextInfo")){
                if ctx["remoteJid"].as_str().is_none_or(|j|j.is_empty()||j==chat){
                    if let Some(q)=ctx["stanzaId"].as_str().filter(|s|valid_id(s)){merge(ledger,q,"manual",None,"",None,"Histórico Baileys")?;return Ok(true)}
                }
            }
        }
        Some(false)=>{
            let text=m["conversation"].as_str().or_else(||m["extendedTextMessage"]["text"].as_str()).or_else(||m["videoMessage"]["caption"].as_str()).or_else(||m["imageMessage"]["caption"].as_str()).unwrap_or("");
            if let Some(link)=single_link(text){
                merge(ledger,id,"review",Some(&link),"Mensagem antiga: confira se já foi respondida.",ts,"Histórico Baileys")?;
                let direct=m;
                if let Some(text)=direct["conversation"].as_str().or_else(||direct["extendedTextMessage"]["text"].as_str()){
                    if let Some(sender)=key["participant"].as_str().or_else(||v["participant"].as_str()){
                        super::recovery::save_quote(ledger,id,sender,text,&link)?;
                    }
                }
                return Ok(true)
            }
        }
        _=>{}
    }
    Ok(false)
}

pub fn invalidate(ledger:&Ledger,id:&str)->Result<()>{merge(ledger,id,"invalidated",None,"Mensagem alterada ou removida",None,"WhatsApp Rust")?;Ok(())}
pub fn observe_multiple(ledger:&Ledger,id:&str,link:&str,ts:i64)->Result<bool>{merge(ledger,id,"review",Some(link),"Mensagem com vários links; revisão manual necessária.",Some(ts),"WhatsApp Rust")}
pub fn observe(ledger:&Ledger,id:&str,link:&str,ts:i64)->Result<bool>{merge(ledger,id,"review",Some(link),"Recebido com envio pausado ou fora da janela de ativação; confira no WhatsApp.",Some(ts),"WhatsApp Rust")}
pub fn video_reply(msg:&wa::Message)->Option<&wa::ContextInfo>{
    let msg=msg.get_base_message();
    msg.video_message.as_option().and_then(|v|v.context_info.as_option())
        .or_else(||msg.document_message.as_option().filter(|d|d.mimetype.as_deref().is_some_and(|s|s.starts_with("video/"))).and_then(|d|d.context_info.as_option()))
}
pub fn record_reply(ledger:&Ledger,id:&str,ctx:&wa::ContextInfo,source:&str)->Result<()>{
    if !valid_id(id){return Ok(())}
    let link=ctx.quoted_message.as_option().and_then(|m|m.text_content()).and_then(single_link);
    merge(ledger,id,"manual",link.as_deref(),"",None,source)?;
    Ok(())
}
pub fn synced(ledger:&Ledger,chat:&str,conv:&wa::Conversation)->Result<usize>{
    if conv.id.as_str()!=chat{return Ok(0)}
    let mut n=0;
    let mut newest:Option<super::recovery::Anchor>=None;
    for row in &conv.messages{
        let Some(w)=row.message.as_option() else{continue};
        let Some(id)=w.key.id.as_deref().filter(|s|valid_id(s)) else{continue};
        if w.key.remote_jid.as_deref().is_some_and(|j|j!=chat){continue}
        let Some(msg)=w.message.as_option() else{continue};
        let ts=w.message_timestamp.and_then(|t|i64::try_from(t).ok()).filter(|t|*t>0&&*t<=super::now()+300);
        if let (Some(ts),Some(from_me))=(ts,w.key.from_me){
            if msg.get_base_message().protocol_message.as_option().is_none()&&newest.as_ref().is_none_or(|a|ts>a.ts){
                newest=Some(super::recovery::Anchor{group:chat.into(),id:id.into(),from_me,ts});
            }
        }
        match w.key.from_me{
            Some(true)=>{
                let context=video_reply(msg);
                if let Some(ctx)=context{
                    if ctx.remote_jid.as_deref().is_none_or(|j|j.is_empty()||j==chat){
                        if let Some(q)=ctx.stanza_id.as_deref().filter(|s|valid_id(s)){record_reply(ledger,q,ctx,"Sincronização WhatsApp")?;n+=1;}
                    }
                }
            }
            Some(false)=>{
                if let Some(link)=msg.text_content().and_then(single_link){
                    merge(ledger,id,"review",Some(&link),"Mensagem sincronizada: confira se já foi respondida.",ts,"Sincronização WhatsApp")?;
                    if let (Some(text),Some(sender))=(super::recovery::plain_text(msg),w.key.participant.as_deref().filter(|s|!s.is_empty()).or(w.participant.as_deref())){super::recovery::save_quote(ledger,id,sender,text,&link)?;}
                    n+=1;
                }
            }
            _=>{}
        }
    }
    if let Some(a)=newest{super::recovery::save_anchor(ledger,&a)?;}
    Ok(n)
}
pub fn recover(ledger:&Ledger)->Result<usize>{
    let _g=ledger.lock.lock().map_err(|_|anyhow::anyhow!("Fila indisponível"))?;
    let mut n=0;
    for e in fs::read_dir(&ledger.dir)?{
        let e=e?;let name=e.file_name().to_string_lossy().into_owned();
        if name.len()!=64||!name.bytes().all(|b|b.is_ascii_hexdigit())||!e.file_type()?.is_file(){continue}
        let old=fs::read_to_string(e.path())?;
        let next=match old.as_str(){"queued"|"downloading"=>"review","sending"=>"uncertain",_=>continue};
        let mut tmp=tempfile::NamedTempFile::new_in(&ledger.dir)?;
        use std::io::Write;tmp.write_all(next.as_bytes())?;tmp.as_file().sync_all()?;tmp.persist(e.path())?;n+=1;
    }
    Ok(n)
}
#[cfg(test)]
mod tests{
    use super::*;
    use std::sync::{Arc,Mutex};
    #[test]fn ids(){assert_eq!(wire_id("123@g.us","false_123@g.us_ABC123_999@lid"),Some("ABC123"));assert!(wire_id("123@g.us","false_456@g.us_ABC").is_none());assert!(wire_id("123@g.us","true_123@g.us_ABC").is_none());}
    #[test]fn reply_recovers_missing_original(){
        let d=tempfile::tempdir().unwrap();let l=Ledger{dir:d.path().to_owned(),lock:Arc::new(Mutex::new(()))};
        let mut ctx=wa::ContextInfo::default();let mut msg=wa::Message::default();msg.conversation=Some("https://fb.watch/a".into());ctx.quoted_message=super::super::MessageField::some(msg);
        record_reply(&l,"ABC",&ctx,"Teste").unwrap();
        assert_eq!(fs::read_to_string(l.path("ABC")).unwrap(),"manual");
        assert!(fs::read_to_string(l.dir.join("meta").join(hash("ABC"))).unwrap().contains("https://fb.watch/a"));
        observe(&l,"ABC","https://fb.watch/a",1).unwrap();assert!(!l.reserve("ABC"));
    }
    #[test]fn cache_quote(){let d=tempfile::tempdir().unwrap();let l=Ledger{dir:d.path().to_owned(),lock:Arc::new(Mutex::new(()))};let v=json!({"key":{"remoteJid":"123@g.us","id":"ABC","fromMe":false},"participant":"999@lid","message":{"conversation":"https://fb.watch/a"}});assert!(cached(&l,"123@g.us",&v).unwrap());assert!(super::super::recovery::quote(&l,&hash("ABC")).is_some());assert_eq!(fs::read_to_string(l.path("ABC")).unwrap(),"review");}
    #[test]fn import_and_recover(){
        let d=tempfile::tempdir().unwrap();let path=d.path().join("old.sqlite");
        let mut db=SqliteConnection::establish(path.to_str().unwrap()).unwrap();
        sql_query("CREATE TABLE jobs(id TEXT,chat TEXT,url TEXT,status TEXT,error TEXT,ts INTEGER)").execute(&mut db).unwrap();
        sql_query("CREATE TABLE replies(chat TEXT,original TEXT)").execute(&mut db).unwrap();
        sql_query("INSERT INTO jobs VALUES ('false_123@g.us_ABC','123@g.us','https://fb.watch/a','sent','',1),('false_123@g.us_DEF','123@g.us','https://fb.watch/b','pending','',2),('false_123@g.us_GHI','123@g.us','https://fb.watch/c','pending','',3)").execute(&mut db).unwrap();
        sql_query("INSERT INTO replies VALUES ('123@g.us','false_123@g.us_DEF_99@lid')").execute(&mut db).unwrap();drop(db);
        let dir=d.path().join("ledger");fs::create_dir(&dir).unwrap();let ledger=Ledger{dir,lock:Arc::new(Mutex::new(()))};
        let before=fs::read(&path).unwrap();let report=import(&ledger,"123@g.us",Some(&path)).unwrap();assert_eq!(report.jobs,3);assert_eq!(fs::read(&path).unwrap(),before);
        assert_eq!(fs::read_to_string(ledger.path("ABC")).unwrap(),"sent");
        assert_eq!(fs::read_to_string(ledger.path("DEF")).unwrap(),"manual");
        assert_eq!(fs::read_to_string(ledger.path("GHI")).unwrap(),"review");
        assert!(!ledger.reserve("ABC"));assert!(!ledger.reserve("DEF"));
        import(&ledger,"123@g.us",Some(&path)).unwrap();assert_eq!(fs::read_to_string(ledger.path("ABC")).unwrap(),"sent");
        assert!(ledger.reserve("NEW"));assert!(ledger.transition("NEW","queued","sending"));recover(&ledger).unwrap();
        assert_eq!(fs::read_to_string(ledger.path("NEW")).unwrap(),"uncertain");
    }
}
