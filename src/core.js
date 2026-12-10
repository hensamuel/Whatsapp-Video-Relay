import {messageKey} from './message-id.js';
import { DatabaseSync } from 'node:sqlite';
const hosts={Facebook:['facebook.com','fb.watch','fb.com'],Instagram:['instagram.com','instagr.am'],Threads:['threads.net','threads.com'],TikTok:['tiktok.com']};
export function platform(url){try{const u=new URL(url);if(!['https:','http:'].includes(u.protocol)||u.username||u.password||u.port)return null;return Object.entries(hosts).find(([,domains])=>domains.some(d=>u.hostname===d||u.hostname.endsWith('.'+d)))?.[0]??null;}catch{return null;}}
export function links(body=''){const out=new Map();for(const m of body.matchAll(/https?:\/\/[^\s<>"'\u200b\u200e\u200f]+/gi)){const raw=m[0].replace(/[.,;!?\])}]+$/g,'');const site=platform(raw);if(!site)continue;const u=new URL(raw);u.hash='';for(const k of [...u.searchParams.keys()])if(k.startsWith('utm_')||['igsh','fbclid','mibextid','_t','_r'].includes(k))u.searchParams.delete(k);out.set(u.href,{url:raw,site});}return [...out.values()];}
export const defaults={group:'',name:'',auto:false,cookies:false,history:250,maxMB:15,interval:60,lastBackend:'chromium'};
export function openStore(file){const db=new DatabaseSync(file);db.exec(`PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000; CREATE TABLE IF NOT EXISTS settings(k TEXT PRIMARY KEY,v TEXT NOT NULL); CREATE TABLE IF NOT EXISTS jobs(id TEXT PRIMARY KEY, chat TEXT NOT NULL,url TEXT NOT NULL,site TEXT NOT NULL,ts INTEGER NOT NULL,status TEXT NOT NULL,error TEXT DEFAULT '',reply TEXT DEFAULT '',updated INTEGER NOT NULL); CREATE TABLE IF NOT EXISTS replies(chat TEXT NOT NULL,original TEXT NOT NULL,reply TEXT NOT NULL,PRIMARY KEY(chat,original));`);const set=db.prepare('INSERT INTO settings VALUES(?,?) ON CONFLICT(k) DO UPDATE SET v=excluded.v');let cached;const settings=()=>({... (cached??= {...defaults,...Object.fromEntries(db.prepare('SELECT k,v FROM settings').all().filter(r=>r.k in defaults).map(r=>[r.k,JSON.parse(r.v)]))})});const save=patch=>{for(const [k,v] of Object.entries(patch))if(k in defaults)set.run(k,JSON.stringify(v));cached=undefined;return settings();};
db.exec('CREATE INDEX IF NOT EXISTS jobs_chat_ts ON jobs(chat,ts); CREATE INDEX IF NOT EXISTS jobs_chat_status ON jobs(chat,status,ts); CREATE TABLE IF NOT EXISTS message_aliases(chat TEXT NOT NULL, canonical TEXT NOT NULL, original TEXT NOT NULL, PRIMARY KEY(chat,canonical));');
const aliasGet=db.prepare('SELECT original FROM message_aliases WHERE chat=? AND canonical=?');
const aliasPut=db.prepare('INSERT OR IGNORE INTO message_aliases VALUES(?,?,?)');
function resolve(chat,id){const key=messageKey(chat,id);return aliasGet.get(chat,key)?.original||id;}
function remember(chat,id){const key=messageKey(chat,id);aliasPut.run(chat,key,id);return resolve(chat,id);}
// Preserve todos os IDs já registrados; colisões inesperadas bloqueiam a inicialização.
for(const {chat,id} of db.prepare('SELECT chat,id FROM jobs UNION SELECT chat,original AS id FROM replies').iterate()){
  const existing=remember(chat,id);if(existing!==id){
    // Uma resposta pode ter sido gravada com variante de participante diferente.
    const old=db.prepare('SELECT status FROM jobs WHERE id=? AND chat=?').get(existing,chat);
    const other=db.prepare('SELECT status FROM jobs WHERE id=? AND chat=?').get(id,chat);
    if(old&&other)throw Error('IDs de mensagens conflitantes: revise o banco antes de trocar de backend');
    if(other&&!old)db.prepare('UPDATE message_aliases SET original=? WHERE chat=? AND canonical=?').run(id,chat,messageKey(chat,id));
  }
}
// Reconcile respostas antigas com o ID preservado do job, sem apagar registros.
for(const row of db.prepare('SELECT chat,original,reply FROM replies').all()){
  const canonical=resolve(row.chat,row.original);
  if(canonical!==row.original)db.prepare('INSERT OR IGNORE INTO replies VALUES(?,?,?)').run(row.chat,canonical,row.reply);
  db.prepare("UPDATE jobs SET status='manual',reply=?,error='',updated=? WHERE chat=? AND id=? AND status NOT IN ('sent','manual')").run(row.reply,Date.now(),row.chat,canonical);
}
const find=db.prepare('SELECT * FROM jobs WHERE id=?');const update=(id,status,error='',reply='')=>db.prepare('UPDATE jobs SET status=?,error=?,reply=?,updated=? WHERE id=?').run(status,error,reply,Date.now(),id);
function ingest(chat,msg){if(msg.fromMe||!msg.id)return;const urls=links(msg.body);if(!urls.length)return;msg={...msg,id:remember(chat,msg.id)};const answered=db.prepare('SELECT reply FROM replies WHERE chat=? AND original=?').get(chat,msg.id);const status=answered?'manual':urls.length>1||msg.review?'review':'pending';db.prepare('INSERT OR IGNORE INTO jobs(id,chat,url,site,ts,status,error,reply,updated) VALUES(?,?,?,?,?,?,?,?,?)').run(msg.id,chat,urls[0].url,urls[0].site,msg.ts||0,status,urls.length>1?'Mais de um link: revisar manualmente.':msg.review?'Histórico do modo leve: confira a conversa antes de aprovar.':'',answered?.reply||'',Date.now());}
function answered(chat,original,reply){original=remember(chat,original);db.prepare('INSERT OR IGNORE INTO replies VALUES(?,?,?)').run(chat,original,reply);const job=find.get(original);if(job&&job.chat===chat&&!['sent','manual'].includes(job.status))update(original,'manual','',reply);}
function recover(){db.exec("UPDATE jobs SET status='pending',error='Download interrompido' WHERE status='downloading'; UPDATE jobs SET status='uncertain',error='Envio interrompido: confira a conversa antes de repetir' WHERE status='sending';");}
return {db,settings,save,resolve,ingest,answered,update,find:id=>find.get(id),recover,list:chat=>db.prepare('SELECT * FROM jobs WHERE chat=? ORDER BY ts DESC,id DESC LIMIT 500').all(chat),next:chat=>db.prepare("SELECT * FROM jobs WHERE chat=? AND status='pending' ORDER BY ts,id LIMIT 1").get(chat),counts:chat=>db.prepare('SELECT status,count(*) AS n FROM jobs WHERE chat=? GROUP BY status').all(chat)};}
