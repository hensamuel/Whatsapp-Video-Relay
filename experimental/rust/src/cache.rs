//! Caixa de entrada durável do grupo selecionado. O ledger anterior continua
//! sendo a autoridade sobre envios; o cache guarda a mensagem para reprocessar.
use super::{Arc,Ledger,Job,Client,Jid,wa,MessageField,MessageExt,control::Control};
use anyhow::{Result,ensure,Context};
use diesel::{Connection,RunQueryDsl,SqliteConnection,sql_query,sql_types::{Text,BigInt,Binary}};
use whatsapp_rust::{InboundDurabilityHook,HistorySyncCaptureHook,HookResult,async_trait,prelude::InboundMessage,protobuf::Message as ProtoMessage};
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct Capture {pub control:Arc<Control>}
#[derive(diesel::QueryableByName)]
struct Row {
    #[diesel(sql_type=BigInt)] seq:i64,
    #[diesel(sql_type=Text)] id:String,
    #[diesel(sql_type=Text)] sender:String,
    #[diesel(sql_type=BigInt)] own:i64,
    #[diesel(sql_type=BigInt)] ts:i64,
    #[diesel(sql_type=BigInt)] epoch:i64,
    #[diesel(sql_type=Binary)] payload:Vec<u8>,
}
#[derive(diesel::QueryableByName)]
struct Count {#[diesel(sql_type=BigInt)] n:i64}
fn open(ledger:&Ledger)->Result<SqliteConnection>{
    let path=ledger.dir.join("inbox.sqlite");
    let mut db=SqliteConnection::establish(path.to_str().context("Caminho SQLite inválido")?)?;
    sql_query("PRAGMA busy_timeout=5000").execute(&mut db)?;
    sql_query("PRAGMA synchronous=FULL").execute(&mut db)?;
    sql_query("PRAGMA cache_size=-512").execute(&mut db)?;
    sql_query("CREATE TABLE IF NOT EXISTS inbox (seq INTEGER PRIMARY KEY, id TEXT NOT NULL, sender TEXT NOT NULL, own INTEGER NOT NULL, ts INTEGER NOT NULL, epoch INTEGER NOT NULL, generation INTEGER NOT NULL, payload BLOB NOT NULL, reply_to TEXT NOT NULL, invalidates TEXT NOT NULL, anchor_ok INTEGER NOT NULL, relevant INTEGER NOT NULL, processed INTEGER NOT NULL DEFAULT 0, UNIQUE(id,sender,own))").execute(&mut db)?;
    sql_query("CREATE INDEX IF NOT EXISTS inbox_pending ON inbox(processed,own,seq)").execute(&mut db)?;
    sql_query("CREATE INDEX IF NOT EXISTS inbox_reply ON inbox(reply_to)").execute(&mut db)?;
    sql_query("CREATE INDEX IF NOT EXISTS inbox_invalidates ON inbox(invalidates)").execute(&mut db)?;
    Ok(db)
}
fn valid_id(id:&str)->bool{!id.is_empty()&&id.len()<=128&&id.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-')}
fn valid_sender(sender:&str)->bool{(sender.ends_with("@lid")||sender.ends_with("@s.whatsapp.net"))&&sender.parse::<Jid>().is_ok()}
pub fn body(msg:&wa::Message)->Option<&str>{
    msg.text_content().filter(|s|!s.is_empty()).or_else(||msg.get_caption())
}
fn insert(db:&mut SqliteConnection,group:&str,id:&str,sender:&str,own:bool,ts:i64,epoch:i64,generation:u64,msg:&wa::Message)->Result<()>{
    if !valid_id(id){return Ok(())}
    let base=msg.get_base_message();
    let reply=if own{super::history::video_reply(msg).filter(|c|c.remote_jid.as_deref().is_none_or(|j|j.is_empty()||j==group)).and_then(|c|c.stanza_id.as_deref()).filter(|id|valid_id(id)).unwrap_or("")}else{""};
    let invalidates=base.protocol_message.as_option().filter(|p|matches!(p.r#type,Some(wa::message::protocol_message::Type::REVOKE|wa::message::protocol_message::Type::MESSAGE_EDIT))).and_then(|p|p.key.as_option()).filter(|k|k.remote_jid.as_deref().is_none_or(|j|j.is_empty()||j==group)).and_then(|k|k.id.as_deref()).filter(|id|valid_id(id)).unwrap_or("");
    let relevant=!reply.is_empty()||!invalidates.is_empty()||(!own&&body(msg).is_some_and(|t|!super::extract_links(t).is_empty()));
    let payload=msg.encode_to_vec();
    // A entrega direta autorizada pode completar uma cópia histórica.
    // Uma cópia histórica jamais substitui a entrega direta, e a mesma
    // entrega não reabre registros já processados.
    sql_query("INSERT INTO inbox(id,sender,own,ts,epoch,generation,payload,reply_to,invalidates,anchor_ok,relevant) VALUES(?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(id,sender,own) DO UPDATE SET epoch=excluded.epoch,generation=excluded.generation,ts=excluded.ts,payload=excluded.payload,reply_to=excluded.reply_to,invalidates=excluded.invalidates,anchor_ok=excluded.anchor_ok,relevant=excluded.relevant,processed=0 WHERE inbox.epoch=0 AND excluded.epoch<0")
        .bind::<Text,_>(id).bind::<Text,_>(sender).bind::<BigInt,_>(if own{1i64}else{0i64}).bind::<BigInt,_>(ts)
        .bind::<BigInt,_>(epoch).bind::<BigInt,_>(generation as i64).bind::<Binary,_>(&payload)
        .bind::<Text,_>(reply).bind::<Text,_>(invalidates).bind::<BigInt,_>(if base.protocol_message.as_option().is_none(){1i64}else{0i64}).bind::<BigInt,_>(if relevant{1i64}else{0i64}).execute(db)?;
    Ok(())
}
fn conversation(db:&mut SqliteConnection,group:&str,conv:&wa::Conversation)->Result<usize>{
    if conv.id.as_str()!=group{return Ok(0)}
    let mut n=0;
    for row in &conv.messages{
        let Some(w)=row.message.as_option() else{continue};
        let (Some(id),Some(own),Some(msg))=(w.key.id.as_deref(),w.key.from_me,w.message.as_option()) else{continue};
        if w.key.remote_jid.as_deref().is_some_and(|j|j!=group){continue}
        let sender=w.key.participant.as_deref().filter(|s|!s.is_empty()).or(w.participant.as_deref()).unwrap_or("");
        let ts=w.message_timestamp.and_then(|t|i64::try_from(t).ok()).unwrap_or(0);
        insert(db,group,id,sender,own,ts,0,0,msg)?;n+=1;
    }
    Ok(n)
}
#[async_trait]
impl InboundDurabilityHook for Capture {
    async fn on_messages(&self,_:Arc<Client>,batch:&[InboundMessage])->HookResult<()>{
        let (group,auto,generation,ledger)=self.control.snapshot();
        if group.is_empty(){return Ok(())}
        let selected=batch.iter().filter(|m|m.info.source.is_group&&m.info.source.chat.to_string()==group).cloned().collect::<Vec<_>>();
        if selected.is_empty(){return Ok(())}
        let control=self.control.clone();
        tokio::task::spawn_blocking(move||->Result<()>{
            let mut db=open(&ledger)?;
            db.transaction::<_,anyhow::Error,_>(|db|{
                for m in selected{
                    let ts=m.info.timestamp.as_secs();
                    let token=if auto{control.capture_token(generation,ts).unwrap_or(0)}else{0};
                    insert(db,&group,m.info.id.as_str(),&m.info.source.sender.to_string(),m.info.source.is_from_me,ts,token,generation,&m.message)?;
                }
                Ok(())
            })
        }).await.map_err(|e|->whatsapp_rust::HookError{Box::new(e)})?.map_err(|e|e.into())
    }
}
#[async_trait]
impl HistorySyncCaptureHook for Capture {
    async fn on_history_sync(&self,_:Arc<Client>,_:&str,_:Option<wa::message::HistorySyncType>,compressed:&[u8])->HookResult<()>{
        let (group,_,_,ledger)=self.control.snapshot();
        if group.is_empty(){return Ok(())}
        // Apenas o grupo autorizado vai para o disco. Não arquivamos conversas
        // privadas nem o bloco integral da conta. A leitura é incremental.
        let bytes=compressed.to_vec();
        tokio::task::spawn_blocking(move||->Result<()>{
            let mut stream=whatsapp_rust::wacore::history_sync::HistorySyncStream::new(&bytes,64*1024*1024);
            let mut db=open(&ledger)?;
            db.transaction::<_,anyhow::Error,_>(|db|{
                while let Some(conv)=stream.next_conversation()?{conversation(db,&group,&conv)?;}
                Ok(())
            })
        }).await.map_err(|e|->whatsapp_rust::HookError{Box::new(e)})?.map_err(|e|e.into())
    }
}
pub fn capture_conversation(ledger:&Ledger,group:&str,conv:&wa::Conversation)->Result<usize>{
    let mut db=open(ledger)?;
    db.transaction::<_,anyhow::Error,_>(|db|conversation(db,group,conv))
}
fn decode(row:&Row)->Result<wa::Message>{Ok(whatsapp_rust::waproto::codec::message_decode(&row.payload)?)}
fn count(db:&mut SqliteConnection,sql:&str,id:&str)->Result<i64>{Ok(sql_query(sql).bind::<Text,_>(id).get_result::<Count>(db)?.n)}
fn blocked(db:&mut SqliteConnection,id:&str)->Result<bool>{
    Ok(count(db,"SELECT count(*) AS n FROM inbox WHERE reply_to=?",id)?>0||
        count(db,"SELECT count(*) AS n FROM inbox WHERE invalidates=?",id)?>0||
        count(db,"SELECT count(DISTINCT sender) AS n FROM inbox WHERE id=? AND own=0 AND sender<>''",id)?>1)
}
fn original(db:&mut SqliteConnection,id:&str)->Result<Option<Row>>{
    Ok(sql_query("SELECT seq,id,sender,own,ts,epoch,payload FROM inbox WHERE id=? AND own=0 ORDER BY (sender<>'') DESC, epoch DESC, seq DESC LIMIT 1").bind::<Text,_>(id).load::<Row>(db)?.pop())
}
fn context(row:&Row,msg:&wa::Message)->Option<wa::ContextInfo>{
    if !valid_sender(&row.sender){return None}
    let mut c=wa::ContextInfo::default();
    c.stanza_id=Some(row.id.clone());c.participant=Some(row.sender.clone());
    c.quoted_message=MessageField::from_box(msg.prepare_for_quote());Some(c)
}
pub fn quote(ledger:&Ledger,id:&str,link:&str)->Result<Option<wa::ContextInfo>>{
    let mut db=open(ledger)?;
    ensure!(!blocked(&mut db,id)?,"Mensagem respondida, alterada ou com identidade ambígua");
    let Some(row)=original(&mut db,id)? else{return Ok(None)};
    let msg=decode(&row)?;
    ensure!(body(&msg).and_then(super::single_link).as_deref()==Some(link),"Link original alterado");
    Ok(context(&row,&msg))
}
pub fn validate(ledger:&Ledger,id:&str,link:&str)->Result<bool>{
    let mut db=open(ledger)?;
    if blocked(&mut db,id)?{return Ok(false)}
    let Some(row)=original(&mut db,id)? else{return Ok(true)}; // citação legada já validada
    Ok(body(&decode(&row)?).and_then(super::single_link).as_deref()==Some(link))
}
pub struct Auto<'a>{pub control:&'a Control,pub client:Arc<Client>,pub tx:&'a mpsc::Sender<Job>,pub generation:u64,pub epoch:i64}
/// Processa respostas e alterações antes dos links. O registro só sai da
/// caixa de entrada depois de projetado no ledger; uma queda permite replay.
static RECONCILE:std::sync::Mutex<()>=std::sync::Mutex::new(());
pub fn reopen_recent(ledger:&Ledger,token:i64,since:i64)->Result<usize>{
    let _serial=RECONCILE.lock().map_err(|_|anyhow::anyhow!("Reconciliação indisponível"))?;
    let mut db=open(ledger)?;
    let rows=sql_query("SELECT seq,id,sender,own,ts,epoch,payload FROM inbox WHERE own=0 AND relevant=1 AND ts>=? AND ts<=? ORDER BY ts DESC,seq DESC LIMIT 256")
        .bind::<BigInt,_>(since).bind::<BigInt,_>(super::now()+300).load::<Row>(&mut db)?;
    let mut count=0;
    for row in rows{
        if !valid_sender(&row.sender)||blocked(&mut db,&row.id)?||body(&decode(&row)?).and_then(super::single_link).is_none(){continue}
        let state=std::fs::read_to_string(ledger.path(&row.id)).unwrap_or_default();
        if !matches!(state.as_str(),""|"review"){continue}
        if row.epoch==token&&row.epoch<0{continue}
        sql_query("UPDATE inbox SET epoch=?,processed=0 WHERE seq=?").bind::<BigInt,_>(token).bind::<BigInt,_>(row.seq).execute(&mut db)?;
        count+=1;
    }
    Ok(count)
}
pub fn reconcile(ledger:&Arc<Ledger>,group:&str,auto:Option<Auto<'_>>)->Result<usize>{
    let _serial=RECONCILE.lock().map_err(|_|anyhow::anyhow!("Reconciliação indisponível"))?;
    if group.is_empty(){return Ok(0)}
    let mut db=open(ledger)?;
    let mut total=0;
    loop{
        let rows=sql_query("SELECT seq,id,sender,own,ts,epoch,payload FROM inbox WHERE processed=0 ORDER BY (reply_to<>'' OR invalidates<>'') DESC,own DESC,seq LIMIT 32").load::<Row>(&mut db)?;
        if rows.is_empty(){break}
        for row in rows{
            let msg=decode(&row)?;
            let base=msg.get_base_message();
            if row.ts>0&&row.ts<=super::now()+300&&base.protocol_message.as_option().is_none(){
                super::recovery::save_anchor(ledger,&super::recovery::Anchor{group:group.into(),id:row.id.clone(),from_me:row.own!=0,ts:row.ts})?;
            }
            if let Some(p)=base.protocol_message.as_option(){
                if matches!(p.r#type,Some(wa::message::protocol_message::Type::REVOKE|wa::message::protocol_message::Type::MESSAGE_EDIT)){
                    if let Some(id)=p.key.as_option().filter(|k|k.remote_jid.as_deref().is_none_or(|j|j.is_empty()||j==group)).and_then(|k|k.id.as_deref()).filter(|id|valid_id(id)){
                        super::history::invalidate(ledger,id)?;
                    }
                }
            }else if row.own!=0{
                if let Some(c)=super::history::video_reply(&msg).filter(|c|c.remote_jid.as_deref().is_none_or(|j|j.is_empty()||j==group)){
                    if let Some(id)=c.stanza_id.as_deref(){super::history::record_reply(ledger,id,c,"Cache Rust")?;}
                }
            }else if let Some(text)=body(&msg){
                let links=super::extract_links(text);
                if links.len()>1{
                    super::history::observe_multiple(ledger,&row.id,&links[0],row.ts)?;
                }else if let Some(link)=links.first().filter(|l|l.len()<=4096){
                    if valid_sender(&row.sender){super::recovery::save_quote(ledger,&row.id,&row.sender,text,link)?;}
                    let mut queued=false;
                    if let Some(a)=auto.as_ref().filter(|a|a.epoch!=0&&row.epoch<0&&a.control.capture_token(a.generation,row.ts)==Some(row.epoch)){
                        if !blocked(&mut db,&row.id)?{
                            if let Some(quote)=context(&row,&msg){
                                if let Ok(permit)=a.tx.try_reserve(){
                                    // Só uma entrega direta da autorização atual pode promover
                                    // um registro histórico em revisão. Estados finais/incertos não mudam.
                                    if ledger.reserve(&row.id)||ledger.transition(&row.id,"review","queued"){
                                        if let Err(e)=ledger.metadata(&row.id,link,""){let _=ledger.transition(&row.id,"queued","review");return Err(e)}
                                        let target:Jid=group.parse().map_err(|_|anyhow::anyhow!("Grupo inválido"))?;
                                        permit.send(Job{id:row.id.clone(),link:link.clone(),client:a.client.clone(),target,quote,ledger:ledger.clone(),generation:a.generation,epoch:a.epoch});
                                        queued=true;
                                    }
                                }else{
                                    // Fila cheia: manter a mensagem durável e
                                    // tentar novamente no próximo ciclo.
                                    return Ok(total)
                                }
                            }
                        }
                    }
                    if !queued{super::history::observe(ledger,&row.id,link,row.ts)?;}
                }
            }
            sql_query("UPDATE inbox SET processed=1 WHERE seq=?").bind::<BigInt,_>(row.seq).execute(&mut db)?;
            total+=1;
        }
    }
    // Limita mensagens comuns; links, respostas e alterações são preservados.
    sql_query("DELETE FROM inbox WHERE processed=1 AND relevant=0 AND seq NOT IN (SELECT seq FROM inbox WHERE relevant=0 ORDER BY ts DESC,seq DESC LIMIT 4000)").execute(&mut db)?;
    Ok(total)
}
pub fn stats(ledger:&Ledger)->Result<(i64,i64)>{
    let mut db=open(ledger)?;
    let n=sql_query("SELECT count(*) AS n FROM inbox").get_result::<Count>(&mut db)?.n;
    let pending=sql_query("SELECT count(*) AS n FROM inbox WHERE processed=0").get_result::<Count>(&mut db)?.n;
    Ok((n,pending))
}
#[derive(diesel::QueryableByName)]
struct AnchorRow{#[diesel(sql_type=Text)] id:String,#[diesel(sql_type=BigInt)] own:i64,#[diesel(sql_type=BigInt)] ts:i64}
pub fn oldest(ledger:&Ledger,group:&str)->Result<Option<super::recovery::Anchor>>{
    let mut db=open(ledger)?;
    let rows=sql_query("SELECT id,own,ts FROM (SELECT id,own,ts FROM inbox WHERE ts>0 AND ts<=? AND anchor_ok=1 ORDER BY ts DESC,seq DESC LIMIT 50) ORDER BY ts ASC LIMIT 1").bind::<BigInt,_>(super::now()+300).load::<AnchorRow>(&mut db)?;
    Ok(rows.into_iter().next().map(|r|super::recovery::Anchor{group:group.into(),id:r.id,from_me:r.own!=0,ts:r.ts}))
}
#[cfg(test)]
mod tests{
    use super::*;
    fn msg(text:&str)->wa::Message{let mut m=wa::Message::default();m.conversation=Some(text.into());m}
    #[test]fn direct_delivery_supersedes_history_once(){
        let d=tempfile::tempdir().unwrap();
        let l=Arc::new(Ledger{dir:d.path().into(),lock:Arc::new(std::sync::Mutex::new(()))});
        let group="123@g.us";let m=msg("https://fb.watch/a");let mut db=open(&l).unwrap();
        insert(&mut db,group,"ABC","999@lid",false,1,0,0,&m).unwrap();drop(db);
        reconcile(&l,group,None).unwrap();
        assert_eq!(stats(&l).unwrap(),(1,0));
        let mut db=open(&l).unwrap();
        insert(&mut db,group,"ABC","999@lid",false,1,-123,2,&m).unwrap();
        assert_eq!(original(&mut db,"ABC").unwrap().unwrap().epoch,-123);
        insert(&mut db,group,"ABC","999@lid",false,1,0,0,&m).unwrap();
        assert_eq!(original(&mut db,"ABC").unwrap().unwrap().epoch,-123);
        drop(db);assert_eq!(stats(&l).unwrap(),(1,1));
        reconcile(&l,group,None).unwrap();
        let mut db=open(&l).unwrap();
        insert(&mut db,group,"ABC","999@lid",false,1,-123,2,&m).unwrap();drop(db);
        assert_eq!(stats(&l).unwrap(),(1,0));
    }
    #[test]fn durable_replay_and_duplicate_guard(){
        let d=tempfile::tempdir().unwrap();let l=Arc::new(Ledger{dir:d.path().into(),lock:Arc::new(std::sync::Mutex::new(()))});
        let group="123@g.us";let mut db=open(&l).unwrap();
        let m=msg("https://fb.watch/a");
        insert(&mut db,group,"ABC","999@lid",false,1,0,0,&m).unwrap();
        insert(&mut db,group,"ABC","999@lid",false,1,0,0,&m).unwrap();drop(db);
        assert_eq!(stats(&l).unwrap(),(1,1));assert_eq!(reconcile(&l,group,None).unwrap(),1);
        assert_eq!(stats(&l).unwrap(),(1,0));assert!(quote(&l,"ABC","https://fb.watch/a").unwrap().is_some());
        assert_eq!(std::fs::read_to_string(l.path("ABC")).unwrap(),"review");
        let mut video=wa::message::VideoMessage::default();let mut ctx=wa::ContextInfo::default();ctx.stanza_id=Some("ABC".into());video.context_info=MessageField::some(ctx);
        let mut reply=wa::Message::default();reply.video_message=MessageField::some(video);
        let mut db=open(&l).unwrap();insert(&mut db,group,"DEF","111@lid",true,2,0,0,&reply).unwrap();drop(db);
        assert!(!validate(&l,"ABC","https://fb.watch/a").unwrap());
        reconcile(&l,group,None).unwrap();assert_eq!(std::fs::read_to_string(l.path("ABC")).unwrap(),"manual");
        assert_eq!(reconcile(&l,group,None).unwrap(),0);
        let mut db=open(&l).unwrap();
        let mut image=wa::message::ImageMessage::default();image.caption=Some("https://tiktok.com/a".into());
        let mut caption=wa::Message::default();caption.image_message=MessageField::some(image);
        insert(&mut db,group,"CAP","999@lid",false,3,0,0,&caption).unwrap();
        insert(&mut db,group,"MULTI","999@lid",false,4,0,0,&msg("https://fb.watch/a https://tiktok.com/b")).unwrap();
        drop(db);reconcile(&l,group,None).unwrap();
        assert!(quote(&l,"CAP","https://tiktok.com/a").unwrap().is_some());
        assert_eq!(std::fs::read_to_string(l.path("MULTI")).unwrap(),"review");
        assert!(super::super::recovery::quote(&l,&super::super::hash("MULTI")).is_none());
    }
}
