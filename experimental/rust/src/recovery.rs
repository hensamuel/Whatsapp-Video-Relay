use super::{Ledger,hash,now,single_link,wa,MessageField,Jid};
use anyhow::{Result,ensure,Context};
use serde::{Serialize,Deserialize};
use std::{fs,path::Path};

#[derive(Clone,Serialize,Deserialize)]
pub struct Anchor{pub group:String,pub id:String,pub from_me:bool,pub ts:i64}
fn valid_id(id:&str)->bool{!id.is_empty()&&id.len()<=128&&id.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-')}
impl Anchor{
    fn valid(&self,group:&str)->bool{self.group==group&&super::control::valid_group(group)&&valid_id(&self.id)&&self.ts>0&&self.ts<=now()+300}
}
fn atomic<T:Serialize>(path:&Path,value:&T)->Result<()>{
    let dir=path.parent().context("Pasta inválida")?;fs::create_dir_all(dir)?;
    let mut tmp=tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(tmp.as_file_mut(),value)?;tmp.as_file().sync_all()?;tmp.persist(path)?;Ok(())
}
fn read<T:serde::de::DeserializeOwned>(path:&Path,limit:u64)->Option<T>{
    if fs::metadata(path).ok()?.len()>limit{return None}
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}
pub fn anchor(ledger:&Ledger,group:&str)->Option<Anchor>{
    read::<Anchor>(&ledger.dir.join("anchor.json"),2048).filter(|a|a.valid(group))
}
pub fn save_anchor(ledger:&Ledger,a:&Anchor)->Result<bool>{
    ensure!(a.valid(&a.group),"Referência inválida");
    let _guard=ledger.lock.lock().map_err(|_|anyhow::anyhow!("Histórico indisponível"))?;
    if anchor(ledger,&a.group).is_some_and(|old|old.ts>a.ts||(old.ts==a.ts&&old.id==a.id)){return Ok(false)}
    atomic(&ledger.dir.join("anchor.json"),a)?;Ok(true)
}
#[derive(Clone,Serialize,Deserialize)]
pub struct Quote{pub id:String,pub sender:String,pub text:String,pub link:String}
impl Quote{
    fn valid(&self)->bool{
        valid_id(&self.id)&&self.sender.len()<=128&&
        (self.sender.ends_with("@lid")||self.sender.ends_with("@s.whatsapp.net"))&&
        self.sender.parse::<Jid>().is_ok()&&self.text.len()<=8192&&self.link.len()<=4096&&single_link(&self.text).as_deref()==Some(self.link.as_str())
    }
    pub fn context(&self)->wa::ContextInfo{
        let mut c=wa::ContextInfo::default();c.stanza_id=Some(self.id.clone());c.participant=Some(self.sender.clone());
        let mut original=wa::Message::default();original.conversation=Some(self.text.clone());
        c.quoted_message=MessageField::some(original);c
    }
}
pub fn save_quote(ledger:&Ledger,id:&str,sender:&str,text:&str,link:&str)->Result<bool>{
    let q=Quote{id:id.into(),sender:sender.into(),text:text.into(),link:link.into()};
    if !q.valid(){return Ok(false)}
    let _guard=ledger.lock.lock().map_err(|_|anyhow::anyhow!("Histórico indisponível"))?;
    atomic(&ledger.dir.join("quotes").join(hash(id)),&q)?;Ok(true)
}
pub fn quote(ledger:&Ledger,key:&str)->Option<Quote>{
    if key.len()!=64||!key.bytes().all(|b|b.is_ascii_hexdigit()){return None}
    read::<Quote>(&ledger.dir.join("quotes").join(key),32768).filter(|q|q.valid()&&hash(&q.id)==key)
}
pub fn plain_text(msg:&wa::Message)->Option<&str>{
    msg.conversation.as_deref().or_else(||msg.extended_text_message.as_option().and_then(|t|t.text.as_deref()))
}
#[cfg(test)]
mod tests{
    use super::*;
    use std::sync::{Arc,Mutex};
    #[test]fn persistence_and_validation(){
        let d=tempfile::tempdir().unwrap();let l=Ledger{dir:d.path().to_owned(),lock:Arc::new(Mutex::new(()))};
        let a=Anchor{group:"123@g.us".into(),id:"ABC".into(),from_me:true,ts:now()};
        assert!(save_anchor(&l,&a).unwrap());assert!(!save_anchor(&l,&a).unwrap());assert!(anchor(&l,"456@g.us").is_none());
        assert_eq!(anchor(&l,"123@g.us").unwrap().id,"ABC");
        assert!(save_quote(&l,"ABC","999@lid","Veja https://fb.watch/a","https://fb.watch/a").unwrap());
        let q=quote(&l,&hash("ABC")).unwrap();assert_eq!(q.context().stanza_id.as_deref(),Some("ABC"));
        assert!(!save_quote(&l,"BAD","999@g.us","https://fb.watch/a","https://fb.watch/a").unwrap());
        assert!(quote(&l,"../anchor.json").is_none());
    }
}
