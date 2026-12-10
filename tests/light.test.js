import test from 'node:test';
import assert from 'node:assert/strict';
import {EventEmitter} from 'node:events';
import {openStore} from '../src/core.js';
import {adaptMessage,historyStore} from '../src/baileys-history.js';
import {messageKey} from '../src/message-id.js';
import {createBaileys} from '../src/baileys.js';
const chat='12345-678@g.us',other='999@g.us',url='https://www.instagram.com/reel/ABC/';
const raw=(id,group=chat,own=false,message={conversation:url},ts=100)=>({key:{remoteJid:group,id,fromMe:own,participant:'100@lid'},message,messageTimestamp:ts});
const asJob=m=>({id:m.id._serialized,fromMe:m.fromMe,body:m.body,ts:m.timestamp,review:m.review});
test('IDs legados com participante e IDs do Baileys correspondem sem duplicar',()=>{
  const s=openStore(':memory:');const legacy=`false_${chat}_ABC_100@lid`;
  s.ingest(chat,{id:legacy,body:url,ts:1,fromMe:false});s.update(legacy,'sent','','reply');
  s.ingest(chat,asJob(adaptMessage(raw('ABC'))));assert.equal(s.list(chat).length,1);assert.equal(s.find(legacy).status,'sent');
  assert.equal(s.resolve(chat,`false_${chat}_ABC`),legacy);assert.equal(messageKey(chat,`false_${chat}_ABC_100@c.us`),`false_${chat}_ABC`);
  s.ingest(other,asJob(adaptMessage(raw('ABC',other))));assert.equal(s.list(other).length,1);s.db.close();
});
test('resposta de vídeo manual do outro backend resolve a mensagem legada',async()=>{
  const s=openStore(':memory:');const legacy=`false_${chat}_ABC_100@lid`;s.ingest(chat,{id:legacy,body:url,ts:1,fromMe:false});
  const reply=adaptMessage(raw('REPLY',chat,true,{ephemeralMessage:{message:{videoMessage:{contextInfo:{stanzaId:'ABC',remoteJid:chat}}}}}));
  assert.equal(reply.type,'video');const q=await reply.getQuotedMessage();s.answered(chat,q.id._serialized,reply.id._serialized);assert.equal(s.find(legacy).status,'manual');s.db.close();
});
test('histórico desconhecido exige aprovação e não entra na fila automática',()=>{
  const s=openStore(':memory:');const h=historyStore(s.db);const historical=h.put(raw('OLD'),false);s.ingest(chat,asJob(historical));assert.equal(s.find(historical.id._serialized).status,'review');assert.equal(s.next(chat),undefined);
  const live=h.put(raw('NEW'),true);s.ingest(chat,asJob(live));assert.equal(s.next(chat).id,live.id._serialized);assert.equal(h.get(chat,`false_${chat}_NEW_100@lid`).review,false);h.put(raw('NEW'),false);assert.equal(h.get(chat,live.id._serialized).review,false);h.prune(chat,1);assert.equal(h.list(chat,20).length,1);s.db.close();
});
test('adaptador leve simulado: espera notificações, filtra grupos, cita original e fecha sessão',async()=>{
  const s=openStore(':memory:');s.save({group:chat});let socket,authClosed=false,destroyed=false,sentArgs,ready=0,received=[];
  const deps={BufferJSON:{},DisconnectReason:{loggedOut:401,badSession:500,connectionReplaced:440},Browsers:{macOS:()=>['Mac','Desktop','1']},pino:()=>({}),useSqliteAuthState:async()=>({state:{},saveCreds:async()=>{},close:()=>authClosed=true}),makeWASocket:()=>socket={ev:new EventEmitter(),destroy:async()=>destroyed=true,groupFetchAllParticipating:async()=>({[chat]:{id:chat,subject:'Vídeos'}}),fetchMessageHistory:async()=>{},sendMessage:async(...args)=>{sentArgs=args;return raw('OUT',chat,true,{videoMessage:{contextInfo:{stanzaId:'LIVE'}}});}}};
  const events={ready:()=>ready++,messages:ms=>received.push(...ms),qr:()=>{},authenticated:()=>{},failure:e=>{throw Error(e);},disconnected:()=>{},invalidate:()=>{}};
  const b=await createBaileys({data:'/tmp',store:s,events,dependencies:deps});await b.initialize();socket.ev.emit('connection.update',{connection:'open'});assert.equal(ready,0);socket.ev.emit('connection.update',{receivedPendingNotifications:true});assert.equal(ready,1);
  socket.ev.emit('messaging-history.set',{messages:[raw('OLD'),raw('OTHER',other)]});assert.equal(received.length,1);assert.equal(received[0].review,true);
  socket.ev.emit('messages.upsert',{type:'notify',messages:[raw('LIVE',chat,false,{conversation:url},Math.floor(Date.now()/1000)+1)]});assert.equal(received[1].review,false);
  const c=await b.getChatById(chat);assert.equal(c.name,'Vídeos');assert.equal((await c.fetchMessages({limit:250})).length,2);const original=await b.getMessageById(`false_${chat}_LIVE`,chat);original.raw.participant=original.raw.key.participant;delete original.raw.key.participant;const sent=await b.sendVideo(chat,'/tmp/test.mp4',original);assert.equal(sent.id._serialized,`true_${chat}_OUT`);assert.equal(sentArgs[2].quoted.key.id,'LIVE');assert.equal(sentArgs[2].quoted.key.participant,'100@lid');assert.equal(sentArgs[1].video.url,'/tmp/test.mp4');
  socket.ev.emit('messages.delete',{keys:[original.raw.key]});assert.equal(await b.getMessageById(`false_${chat}_LIVE`,chat),undefined);await b.destroy();assert.ok(authClosed&&destroyed);s.db.close();
});
