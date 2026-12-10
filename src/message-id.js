// O WhatsApp Web inclui opcionalmente o participante no ID serializado.
// Baileys usa o ID da mensagem e o JID do grupo em campos separados.
export function messageKey(chat,id){
  if(typeof id!=='string'||!id)return '';
  for(const own of ['false','true']){
    const prefix=`${own}_${chat}_`;
    if(id.startsWith(prefix)){
      const tail=id.slice(prefix.length);
      const match=/^([A-Za-z0-9-]+)(?:_[^_]+@(?:lid|c\.us|s\.whatsapp\.net))?$/.exec(tail);
      if(match)return `${own}_${chat}_${match[1]}`;
    }
  }
  return id;
}
export function wireId(chat,id){const key=messageKey(chat,id);const prefix=key.startsWith(`false_${chat}_`)?`false_${chat}_`:`true_${chat}_`;return key.startsWith(prefix)?key.slice(prefix.length):null;}
