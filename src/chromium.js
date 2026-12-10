import path from 'node:path';
import {access} from 'node:fs/promises';
import {messageKey} from './message-id.js';
export async function createChromium({data,events}){
  const {default:wweb}=await import('whatsapp-web.js');
  const {Client,LocalAuth,MessageMedia}=wweb;
  let executablePath;
  for(const p of [process.env.HVR_CHROME,'/usr/bin/google-chrome-stable','/usr/bin/google-chrome','/opt/google/chrome/chrome','/usr/bin/chromium'].filter(Boolean))try{await access(p);executablePath=p;break;}catch{}
  if(!executablePath)throw Error('Instale o Chromium ou defina HVR_CHROME');
  const args=['--disable-dev-shm-usage'];
  // Não bloquear imagens, mídia, workers, WebRTC ou timers: o WhatsApp depende deles.
  if(process.env.HVR_CHROMIUM_OPTIMIZE!=='0')args.push('--disable-extensions','--disable-background-networking','--disable-component-update','--disable-sync','--disk-cache-size=33554432');
  const client=new Client({authStrategy:new LocalAuth({dataPath:path.join(data,'session')}),puppeteer:{executablePath,headless:true,args}});
  let recent=new Map();
  client.on('qr',events.qr);client.on('authenticated',events.authenticated);client.on('ready',events.ready);client.on('auth_failure',events.failure);client.on('disconnected',events.disconnected);
  client.on('message_create',m=>events.messages([m]));
  return {
    initialize:()=>client.initialize(),destroy:()=>client.destroy(),
    getChats:()=>client.getChats(),getChatById:async id=>{
      const chat=await client.getChatById(id);if(!chat?.isGroup)return chat;
      return {isGroup:true,id:chat.id,name:chat.name,fetchMessages:async opts=>{const messages=await chat.fetchMessages(opts);recent=new Map(messages.filter(m=>m.id?._serialized).map(m=>[messageKey(id,m.id._serialized),m.id._serialized]));return messages;}};
    },
    getMessageById:(id,chat)=>client.getMessageById(recent.get(messageKey(chat,id))||id),
    sendVideo:(chat,file,original)=>client.sendMessage(chat,MessageMedia.fromFilePath(file),{quotedMessageId:original.id._serialized,ignoreQuoteErrors:false,sendMediaAsDocument:false,sendSeen:false})
  };
}
