import path from 'node:path';
import {historyStore,isGroup,adaptMessage} from './baileys-history.js';

// O adaptador recebe as mesmas operações do Chromium; nenhum Chromium é importado.
export async function createBaileys({data,store,events,dependencies}){
  let lib=dependencies;
  if(!lib){try{lib=await import('../light/dependencies.js');}catch{throw Error('Modo leve: execute ./install-light.sh para instalar as dependências.');}}
  const {makeWASocket,useSqliteAuthState,BufferJSON,DisconnectReason,Browsers,pino}=lib;
  const history=historyStore(store.db,BufferJSON);
  const auth=await useSqliteAuthState({dbPath:path.join(data,'baileys-auth.sqlite')});
  const logger=pino({level:'silent'});
  let socket,closed=false,opened=false,pending=false,online=false,onlineSince=0,timer=null,retry=0,failed=false;
  let groupCache=new Map(),groupCacheAt=0,requestAt=new Map();
  function reject(error){failed=true;online=false;events.failure(error?.message||String(error));}
  function check(){if(closed||failed||!online)throw Error('Modo leve não conectado ou sincronizando');}
  function ready(){if(!online&&opened&&pending&&!failed&&!closed){online=true;onlineSince=Math.floor(Date.now()/1000);retry=0;events.ready();}}
  function batch(rawMessages,live){
    if(closed||failed)return;
    const group=store.settings().group;if(!group)return;
    const items=[];
    try{
      for(const raw of rawMessages||[]){if(raw?.key?.remoteJid!==group)continue;
        // Mensagens de histórico (ou atrasadas) desconhecidas exigem conferência.
        const isLive=live&&online&&Number(raw.messageTimestamp)>onlineSince;
        const m=history.put(raw,isLive);if(m)items.push(m);
      }
      history.prune(group,Math.max(4000,store.settings().history*2));
      if(items.length)events.messages(items);
    }catch(e){reject(e);}
  }
  function invalidate(key){if(!key||!isGroup(key.remoteJid)||!key.id)return;const chat=key.remoteJid;
    const id=`${!!key.fromMe}_${chat}_${key.id}`;history.remove(chat,id);
    const job=store.find(store.resolve(chat,id));
    if(job&&job.chat===chat&&['pending','review','downloading','failed'].includes(job.status))store.update(job.id,'skipped','Mensagem original alterada ou removida; confira no WhatsApp.');
  }
  function attach(){
    if(closed||failed)return;opened=false;pending=false;online=false;groupCacheAt=0;
    const current=makeWASocket({auth:auth.state,logger,browser:Browsers.macOS('Desktop'),syncFullHistory:false,markOnlineOnConnect:false,
      getMessage:async key=>{if(!key.fromMe||key.remoteJid!==store.settings().group)return undefined;const id=`true_${key.remoteJid}_${key.id}`;if(!history.isOutbound(key.remoteJid,id))return undefined;return history.get(key.remoteJid,id)?.raw?.message;}});
    socket=current;
    const active=()=>socket===current&&!closed&&!failed;
    current.ev.on('creds.update',()=>{if(active())void auth.saveCreds().catch(reject);});
    current.ev.on('messaging-history.set',({messages})=>{if(active())batch(messages,false);});
    current.ev.on('messages.upsert',({messages,type,requestId})=>{if(active())batch(messages,type==='notify'&&!requestId);});
    current.ev.on('messages.delete',value=>{if(!active())return;try{if(value.keys)for(const k of value.keys)invalidate(k);else if(value.jid===store.settings().group&&value.all){history.clear(value.jid);store.save({auto:false});events.invalidate();}}catch(e){reject(e);}});
    current.ev.on('messages.update',updates=>{if(!active())return;try{for(const {key,update} of updates)if(Object.hasOwn(update,'message')||update.messageStubType)invalidate(key);}catch(e){reject(e);}});
    current.ev.on('groups.update',()=>{groupCacheAt=0;});current.ev.on('group-participants.update',()=>{groupCacheAt=0;});
    current.ev.on('connection.update',update=>{
      if(!active())return;
      if(update.qr)events.qr(update.qr);
      if(update.connection==='open'){opened=true;events.authenticated();ready();}
      if(update.receivedPendingNotifications===true){pending=true;ready();}
      if(update.connection==='close'){
        online=opened=pending=false;const code=update.lastDisconnect?.error?.output?.statusCode;
        if(code===DisconnectReason.loggedOut||code===DisconnectReason.badSession||code===DisconnectReason.connectionReplaced){events.disconnected('Sessão leve encerrada; verifique os aparelhos conectados.');return;}
        events.disconnected('Reconectando o modo leve');
        timer=setTimeout(()=>{try{attach();}catch(e){reject(e);}},Math.min(60000,2000*2**Math.min(retry++,5)));
      }
    });
  }
  async function groups(){check();if(Date.now()-groupCacheAt>300000){const result=await socket.groupFetchAllParticipating();groupCache=new Map(Object.values(result).filter(g=>isGroup(g.id)).map(g=>[g.id,{id:{_serialized:g.id},name:g.subject,isGroup:true}]));groupCacheAt=Date.now();}return [...groupCache.values()];}
  return {
    initialize:async()=>attach(),
    destroy:async()=>{closed=true;online=false;clearTimeout(timer);try{await socket?.destroy();}finally{auth.close();}},
    getChats:groups,
    getChatById:async id=>{if(!isGroup(id))return null;await groups();const chat=groupCache.get(id);if(!chat)return null;return {...chat,fetchMessages:async({limit})=>{
      check();const items=history.list(id,limit);
      // A solicitação remota é assíncrona; a resposta é tratada em messaging-history.set.
      if(items.length&&items.length<limit&&Date.now()-(requestAt.get(id)||0)>300000){requestAt.set(id,Date.now());const oldest=items[0].raw;void socket.fetchMessageHistory(Math.min(50,limit-items.length),oldest.key,oldest.messageTimestamp).catch(()=>{});}
      return items;
    }};},
    getMessageById:async(id,chat)=>{check();return history.get(chat,id);},
    sendVideo:async(chat,file,original)=>{check();
      const raw=original.raw;
      const participant=raw?.participant;
      if(raw?.key&&!raw.key.participant&&typeof participant==='string'&&/^[^@\s]+@(s\.whatsapp\.net|lid)$/.test(participant))raw.key.participant=participant;
      if(chat!==store.settings().group||raw?.key?.remoteJid!==chat||!raw?.key?.participant||!raw?.message||original.fromMe)throw Error('Citação original incompleta no modo leve');
      const sent=await socket.sendMessage(chat,{video:{url:file},mimetype:'video/mp4'},{quoted:original.raw});
      if(sent?.key?.id){history.put(sent,true);history.markOutbound(chat,`true_${chat}_${sent.key.id}`);return {id:{_serialized:`true_${chat}_${sent.key.id}`}};}throw Error('Envio sem ID confirmado');
    }
  };
}
