// Opt-in logger: source locations and levels only, never arbitrary protocol contents.
struct HistoryLogger;
static LOGGER:HistoryLogger=HistoryLogger;
impl log::Log for HistoryLogger{
    fn enabled(&self,m:&log::Metadata<'_>)->bool{
        m.level()<=log::Level::Debug && (m.target().contains("history_sync")||m.target().contains("::pdo"))
    }
    fn log(&self,r:&log::Record<'_>){
        if self.enabled(r.metadata()){
            eprintln!("[Biblioteca] {} {}:{} (conteúdo omitido)",r.level(),r.target(),r.line().unwrap_or(0));
        }
    }
    fn flush(&self){}
}
pub fn init(){
    if std::env::var("WVR_HISTORY_DEBUG").as_deref()==Ok("1"){
        if log::set_logger(&LOGGER).is_ok(){
            log::set_max_level(log::LevelFilter::Debug);
            eprintln!("[Histórico] Diagnóstico interno ativo (metadados de log, sem conteúdo)");
        }
    }
}
