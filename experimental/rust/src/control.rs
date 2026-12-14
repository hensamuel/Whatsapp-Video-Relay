use super::{Ledger,hash,now,Arc,Mutex,AtomicI64,Ordering};
use anyhow::{Context,Result,ensure};
use std::{fs,path::{Path,PathBuf},env};
use serde::{Serialize,Deserialize};

#[derive(Clone,Default,Serialize,Deserialize)]
pub struct Preferences { pub group:String, #[serde(default)] pub name:String, #[serde(default)] pub auto:bool, #[serde(default)] pub auto_since:i64, #[serde(default)] pub auto_token:i64 }
struct Runtime { prefs:Preferences, auto:bool, generation:u64, active_since:i64, ledger:Arc<Ledger>, checked:bool, checking:bool, report:Option<serde_json::Value>, sync_count:usize }
pub struct Control { base:PathBuf, state:Mutex<Runtime>, ledger_lock:Arc<Mutex<()>> }
pub fn valid_group(group:&str)->bool {
    group.split_once('@').is_some_and(|(local,server)| server=="g.us"&&!local.is_empty()&&local.len()<=64&&local.bytes().all(|b|b.is_ascii_digit()||b==b'-'))
}
impl Control {
    fn ledger(base:&Path,group:&str,lock:Arc<Mutex<()>>)->Result<Arc<Ledger>>{
        let dir=base.join("jobs").join(hash(group));
        fs::create_dir_all(&dir)?;
        Ok(Arc::new(Ledger{dir,lock}))
    }
    fn new_token()->i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos().min(i64::MAX as u128) as i64 }
    fn save(base:&Path,prefs:&Preferences)->Result<()>{
        let mut tmp=tempfile::NamedTempFile::new_in(base)?;
        serde_json::to_writer(tmp.as_file_mut(),prefs)?;
        tmp.as_file().sync_all()?;
        tmp.persist(base.join("settings.json"))?;
        Ok(())
    }
    pub fn open(base:&Path)->Result<Self>{
        let mut prefs:Preferences=match fs::read(base.join("settings.json")){
            Ok(b)=>serde_json::from_slice(&b).context("Configuração inválida")?,
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Preferences::default(),
            Err(e)=>return Err(e.into()),
        };
        if let Ok(group)=env::var("WVR_GROUP"){if prefs.group!=group{prefs=Preferences{group,name:String::new(),auto:false,auto_since:0,auto_token:0};}}
        ensure!(prefs.group.is_empty()||valid_group(&prefs.group),"Grupo inválido");
        if prefs.auto&&(prefs.auto_since<=0||prefs.auto_token<=0) {prefs.auto_since=now().saturating_sub(86400);prefs.auto_token=Self::new_token();Self::save(base,&prefs)?;}
        let auto=false;
        if env::var("WVR_SEND").as_deref()==Ok("1"){eprintln!("Ativação pelo terminal desabilitada nesta versão; verifique o histórico pelo painel.");}
        let ledger_lock=Arc::new(Mutex::new(()));
        let ledger=Self::ledger(base,&prefs.group,ledger_lock.clone())?;
        for entry in fs::read_dir(base.join("jobs"))? {let e=entry?;let name=e.file_name().to_string_lossy().into_owned();if name.len()==64&&name.bytes().all(|b|b.is_ascii_hexdigit())&&e.file_type()?.is_dir(){super::history::recover(&Ledger{dir:e.path(),lock:ledger_lock.clone()})?;}}
        Ok(Self{base:base.to_owned(),state:Mutex::new(Runtime{prefs,auto,generation:1,active_since:now(),ledger,checked:false,checking:false,report:None,sync_count:0}),ledger_lock})
    }
    pub fn snapshot(&self)->(String,bool,u64,Arc<Ledger>){
        let s=self.state.lock().unwrap();
        (s.prefs.group.clone(),s.auto,s.generation,s.ledger.clone())
    }
    pub fn display(&self)->(Preferences,bool,Arc<Ledger>){
        let s=self.state.lock().unwrap();(s.prefs.clone(),s.auto,s.ledger.clone())
    }
    pub fn history_status(&self)->serde_json::Value{let s=self.state.lock().unwrap();serde_json::json!({"checked":s.checked,"checking":s.checking,"report":s.report,"sync_count":s.sync_count})}
    pub fn note_sync(&self,group:&str,count:usize){let mut s=self.state.lock().unwrap();if s.prefs.group==group{s.sync_count=s.sync_count.saturating_add(count);}}
    pub fn check_history(&self)->Result<serde_json::Value>{
        let (ledger,group)={
            let mut s=self.state.lock().unwrap();
            ensure!(!s.auto&&!s.checking&&!s.prefs.group.is_empty(),"Pause o envio, selecione um grupo e aguarde a verificação atual");
            s.checked=false;s.report=None;s.checking=true;
            (s.ledger.clone(),s.prefs.group.clone())
        };
        let path=super::history::legacy_path();
        let result=super::history::import(&ledger,&group,path.as_deref()).and_then(|r|Ok(serde_json::to_value(r)?));
        let mut s=self.state.lock().unwrap();
        s.checking=false;
        if let Ok(report)=&result{s.report=Some(report.clone());s.checked=true;}
        result
    }
    pub fn restore(&self)->Result<()> {
        let mut s=self.state.lock().unwrap();
        if s.checked&&s.prefs.auto&&!s.auto&&!s.prefs.group.is_empty(){
            s.auto=true;s.active_since=s.prefs.auto_since;s.generation=s.generation.wrapping_add(1);
            println!("Envio automático restaurado para o grupo autorizado");
        }
        Ok(())
    }
    // Autorização persistente separada do transporte: somente entregas
    // diretas recebem a marca; histórico consultado continua em revisão.
    pub fn capture_token(&self,generation:u64,timestamp:i64)->Option<i64>{
        let s=self.state.lock().unwrap();
        (s.auto&&s.checked&&s.generation==generation&&s.active_since>0&&s.prefs.auto_token>0&&timestamp>=s.active_since&&timestamp<=now()+300&&!s.prefs.group.is_empty()).then_some(-s.prefs.auto_token)
    }
    pub fn authorized(&self,generation:u64)->bool{
        let s=self.state.lock().unwrap();s.auto&&s.generation==generation&&!s.prefs.group.is_empty()
    }
    pub fn approve(&self,generation:u64,ledger:&Ledger,id:&str)->bool{
        let s=self.state.lock().unwrap();
        s.auto&&s.generation==generation&&std::ptr::eq(s.ledger.as_ref(),ledger)&&(ledger.transition(id,"review","queued")||ledger.transition(id,"failed","queued"))
    }
    pub fn dismiss(&self,generation:u64,ledger:&Ledger,key:&str,answered:bool)->bool{
        let s=self.state.lock().unwrap();
        if s.generation!=generation||!std::ptr::eq(s.ledger.as_ref(),ledger){return false}
        let next=if answered{"manual"}else{"invalidated"};
        if key.len()!=64||!key.bytes().all(|b|b.is_ascii_hexdigit()){return false}
        let Ok(_guard)=ledger.lock.lock() else{return false};
        let path=ledger.dir.join(key);
        let Ok(old)=fs::read_to_string(&path) else{return false};
        if !matches!(old.as_str(),"review"|"failed"|"uncertain"){return false}
        let result=(||->Result<()>{use std::io::Write;let mut tmp=tempfile::NamedTempFile::new_in(&ledger.dir)?;tmp.write_all(next.as_bytes())?;tmp.as_file().sync_all()?;tmp.persist(path)?;Ok(())})();
        result.is_ok()
    }
    pub fn begin_send(&self,generation:u64,connected:&AtomicI64,epoch:i64,ledger:&Ledger,id:&str)->bool{
        let s=self.state.lock().unwrap();
        s.auto&&s.generation==generation&&epoch!=0&&connected.load(Ordering::Acquire)==epoch&&ledger.transition(id,"downloading","sending")
    }
    pub fn select(&self,group:String,name:String)->Result<()>{
        ensure!(valid_group(&group),"Grupo inválido");
        let mut s=self.state.lock().unwrap();
        ensure!(!s.auto&&!s.checking,"Pause o envio e aguarde a verificação antes de trocar de grupo");
        let prefs=Preferences{group,name,auto:false,auto_since:0,auto_token:0};
        let ledger=Self::ledger(&self.base,&prefs.group,self.ledger_lock.clone())?;
        Self::save(&self.base,&prefs)?;
        s.prefs=prefs;s.ledger=ledger;s.checked=false;s.report=None;s.sync_count=0;s.generation=s.generation.wrapping_add(1);
        Ok(())
    }
    pub fn toggle(&self,auto:bool,ready:bool)->Result<()>{
        let mut s=self.state.lock().unwrap();
        ensure!(!auto||(ready&&!s.prefs.group.is_empty()&&s.checked),"Conecte, selecione um grupo e verifique o histórico antes de ativar");
        let mut prefs=s.prefs.clone();
        if prefs.auto!=auto {prefs.auto_since=if auto{now().saturating_sub(86400)}else{0};prefs.auto_token=if auto{Self::new_token()}else{0};}
        prefs.auto=auto;Self::save(&self.base,&prefs)?;s.prefs=prefs;
        if s.auto!=auto {s.auto=auto;s.active_since=s.prefs.auto_since;s.generation=s.generation.wrapping_add(1);}
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]fn group_validation(){assert!(valid_group("123-456@g.us"));assert!(!valid_group("123@s.whatsapp.net"));assert!(!valid_group("@g.us"));}
    #[test]fn approval_and_dismissal(){let d=tempfile::tempdir().unwrap();let c=Control::open(d.path()).unwrap();c.select("123@g.us".into(),"Teste".into()).unwrap();let (_,_,generation,l)=c.snapshot();l.update("ABC","review").unwrap();assert!(!c.approve(generation,&l,"ABC"));{let mut s=c.state.lock().unwrap();s.checked=true;}c.toggle(true,true).unwrap();let (_,_,generation,l)=c.snapshot();assert!(c.approve(generation,&l,"ABC"));assert!(!c.approve(generation,&l,"ABC"));l.update("DEF","uncertain").unwrap();assert!(!c.approve(generation,&l,"DEF"));assert!(c.dismiss(generation,&l,&hash("DEF"),true));assert!(!c.dismiss(generation,&l,&hash("DEF"),false));assert!(!c.approve(generation,&l,"DEF"));}
    #[test]fn startup_restores_before_connection(){
        let d=tempfile::tempdir().unwrap();
        let c=Control::open(d.path()).unwrap();
        c.select("123@g.us".into(),"Teste".into()).unwrap();
        c.state.lock().unwrap().checked=true;
        c.toggle(true,true).unwrap();
        let p=c.display().0;
        drop(c);
        let c=Control::open(d.path()).unwrap();
        assert!(!c.snapshot().1);
        c.state.lock().unwrap().checked=true;
        c.restore().unwrap();
        let (_,active,generation,_)=c.snapshot();
        assert!(active);
        assert_eq!(c.capture_token(generation,p.auto_since),Some(-p.auto_token));
        assert!(c.capture_token(generation,p.auto_since-1).is_none());
        c.toggle(false,false).unwrap();
        drop(c);
        let c=Control::open(d.path()).unwrap();
        c.state.lock().unwrap().checked=true;c.restore().unwrap();
        assert!(!c.snapshot().1);
    }
    #[test]fn persistence_format(){let d=tempfile::tempdir().unwrap();let p=Preferences{group:"123@g.us".into(),name:"Teste".into(),auto:true,auto_since:123,auto_token:456};Control::save(d.path(),&p).unwrap();let r:Preferences=serde_json::from_slice(&fs::read(d.path().join("settings.json")).unwrap()).unwrap();assert_eq!(r.group,p.group);assert_eq!(r.name,p.name);assert!(r.auto);assert_eq!(r.auto_since,123);assert_eq!(r.auto_token,456);}
}
