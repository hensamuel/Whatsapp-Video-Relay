import {wireId} from './message-id.js';
export const isGroup=id=>typeof id==='string'&&id.endsWith('@g.us');
const wrappers=['ephemeralMessage','viewOnceMessage','viewOnceMessageV2','viewOnceMessageV2Extension','documentWithCaptionMessage'];
export function content(message){let value=message||{};for(let i=0;i<8;i++){const wrap=wrappers.find(k=>value[k]?.message);if(!wrap)break;value=value[wrap].message;}return value;}
export function adaptMessage(raw,review=false){
  const k=raw?.key;const chat=k?.remoteJid;if(!isGroup(chat)||typeof k.id!=='string'||!k.id||typeof k.fromMe!=='boolean')return null;
  const m=content(raw.message);const doc=m.documentMessage;const video=m.videoMessage;const media=video||doc;const text=m.extendedTextMessage;
  const ctx=media?.contextInfo;const quoted=ctx?.stanzaId;
  const id=`${k.fromMe}_${chat}_${k.id}`;
  return {id:{_serialized:id},raw,review,fromMe:k.fromMe,from:chat,to:chat,timestamp:Number(raw.messageTimestamp)||0,
    body:m.conversation||text?.text||media?.caption||m.imageMessage?.caption||'',type:video?'video':doc?'document':'chat',_data:{mimetype:media?.mimetype},
    hasQuotedMsg:!!quoted,getQuotedMessage:async()=>ctx?.remoteJid&&ctx.remoteJid!==chat?null:{id:{_serialized:`false_${chat}_${quoted}`}}};
}
export function historyStore(db,codec={}){
  db.exec('CREATE TABLE IF NOT EXISTS baileys_history(chat TEXT NOT NULL,id TEXT NOT NULL,ts INTEGER NOT NULL,live INTEGER NOT NULL,payload TEXT NOT NULL, PRIMARY KEY(chat,id)); CREATE INDEX IF NOT EXISTS baileys_history_recent ON baileys_history(chat,ts DESC); CREATE TABLE IF NOT EXISTS baileys_outbound(chat TEXT NOT NULL,id TEXT NOT NULL,PRIMARY KEY(chat,id));');
  const put=db.prepare('INSERT INTO baileys_history VALUES(?,?,?,?,?) ON CONFLICT(chat,id) DO UPDATE SET ts=excluded.ts,live=max(live,excluded.live),payload=CASE WHEN live=1 AND excluded.live=0 THEN payload ELSE excluded.payload END');
  const get=db.prepare('SELECT * FROM baileys_history WHERE chat=? AND id=?');
  const decode=r=>r&&adaptMessage(JSON.parse(r.payload,codec.reviver),!r.live);
  return {markOutbound:(chat,id)=>db.prepare('INSERT OR IGNORE INTO baileys_outbound VALUES(?,?)').run(chat,id),isOutbound:(chat,id)=>!!db.prepare('SELECT 1 FROM baileys_outbound WHERE chat=? AND id=?').get(chat,id),put(raw,live){const m=adaptMessage(raw,!live);if(!m||!raw.message)return null;const payload=JSON.stringify(raw,codec.replacer);if(payload.length>1024*1024)return null;put.run(raw.key.remoteJid,m.id._serialized,m.timestamp,live?1:0,payload);return m;},
    list:(chat,limit)=>db.prepare('SELECT * FROM baileys_history WHERE chat=? ORDER BY ts DESC,id DESC LIMIT ?').all(chat,limit).reverse().map(decode).filter(Boolean),
    get:(chat,id)=>{const raw=wireId(chat,id);return raw?decode(get.get(chat,`${id.startsWith('true_')}_${chat}_${raw}`)):null;},
    remove:(chat,id)=>db.prepare('DELETE FROM baileys_history WHERE chat=? AND id=?').run(chat,id),
    clear:chat=>{db.prepare('DELETE FROM baileys_history WHERE chat=?').run(chat);db.prepare('DELETE FROM baileys_outbound WHERE chat=?').run(chat);},
    prune(chat,limit=4000){db.prepare('DELETE FROM baileys_history WHERE chat=? AND id NOT IN (SELECT id FROM baileys_history WHERE chat=? ORDER BY ts DESC,id DESC LIMIT ?)').run(chat,chat,limit);db.prepare('DELETE FROM baileys_outbound WHERE chat=? AND id NOT IN (SELECT id FROM baileys_history WHERE chat=?)').run(chat,chat);}
  };
}
