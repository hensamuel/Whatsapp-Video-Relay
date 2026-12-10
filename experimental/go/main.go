package main

import (
 "context"
 "crypto/sha256"
 "encoding/hex"
 "errors"
 "fmt"
 "log"
 "net/url"
 "os"
 "os/exec"
 "os/signal"
 "path/filepath"
 "strings"
 "sync"
 "sync/atomic"
 "syscall"
 "time"

 _ "github.com/mattn/go-sqlite3"
 qrcode "github.com/skip2/go-qrcode"
 "go.mau.fi/whatsmeow"
 "go.mau.fi/whatsmeow/proto/waE2E"
 "go.mau.fi/whatsmeow/store/sqlstore"
 "go.mau.fi/whatsmeow/types"
 "go.mau.fi/whatsmeow/types/events"
 "google.golang.org/protobuf/proto"
)

type ledger struct { dir string; mu sync.Mutex }
func (l *ledger) path(id string) string {
 sum:=sha256.Sum256([]byte(id));return filepath.Join(l.dir,hex.EncodeToString(sum[:]))
}
// Reserva durável, antes de admitir trabalho. Estados incertos nunca são reenviados.
func (l *ledger) reserve(id string) bool {
 l.mu.Lock();defer l.mu.Unlock()
 f,e:=os.OpenFile(l.path(id),os.O_CREATE|os.O_EXCL|os.O_WRONLY,0600);if e!=nil{return false}
 _,e=f.WriteString("queued");if e==nil{e=f.Sync()};ce:=f.Close();return e==nil&&ce==nil
}
func (l *ledger) state(id string) string { b,_:=os.ReadFile(l.path(id));return string(b) }
func (l *ledger) update(id,state string) error {
 l.mu.Lock();defer l.mu.Unlock()
 return l.write(id,state)
}
func (l *ledger) write(id,state string) error {
 p:=l.path(id);f,e:=os.CreateTemp(l.dir,"state-");if e!=nil{return e};defer os.Remove(f.Name())
 if _,e=f.WriteString(state);e==nil{e=f.Sync()};ce:=f.Close();if e!=nil{return e};if ce!=nil{return ce};return os.Rename(f.Name(),p)
}
func(l *ledger) transition(id,old,next string) bool {
 l.mu.Lock();defer l.mu.Unlock();return l.state(id)==old&&l.write(id,next)==nil
}
func singleLink(text string) string {
 var found string
 for _,word:=range strings.Fields(text){
  w:=strings.Trim(word,"<>\"'()[]{}.,!?;")
  u,e:=url.Parse(w);if e!=nil||u.User!=nil||u.Port()!=""||(u.Scheme!="http"&&u.Scheme!="https"){continue}
  h:=strings.ToLower(u.Hostname());ok:=false
  for _,d:=range []string{"facebook.com","fb.watch","fb.com","instagram.com","instagr.am","threads.net","threads.com","tiktok.com"}{if h==d||strings.HasSuffix(h,"."+d){ok=true;break}}
  if !ok{continue};if found!=""&&found!=w{return ""};found=w
 };return found
}

type job struct { id,link string; sender types.JID; msg *waE2E.Message }
func process(ctx context.Context,cli *whatsmeow.Client,group types.JID,l *ledger,j job,script string){
 if !l.transition(j.id,"queued","downloading"){return}
 defer func(){l.transition(j.id,"downloading","failed");l.transition(j.id,"sending","uncertain")}()
 if !cli.IsLoggedIn(){return}
 dir,e:=os.MkdirTemp("","wvr-go-");if e!=nil{return};defer os.RemoveAll(dir)
 c:=exec.CommandContext(ctx,script,j.link,dir);c.Stdout=nil;c.Stderr=nil
 if e=c.Run();e!=nil{log.Print("Falha no download/conversão");return}
 file:=filepath.Join(dir,"video.mp4");st,e:=os.Stat(file);if e!=nil||st.Size()<=0||st.Size()>15728640{return}
 data,e:=os.ReadFile(file);if e!=nil{return}
 up,e:=cli.Upload(ctx,data,whatsmeow.MediaVideo);if e!=nil{log.Print("Falha no upload");return}
 if !cli.IsLoggedIn()||ctx.Err()!=nil{return}
 if !l.transition(j.id,"downloading","sending"){return}
 m:=&waE2E.Message{VideoMessage:&waE2E.VideoMessage{
  URL:proto.String(up.URL),DirectPath:proto.String(up.DirectPath),MediaKey:up.MediaKey,FileSHA256:up.FileSHA256,FileEncSHA256:up.FileEncSHA256,FileLength:proto.Uint64(up.FileLength),Mimetype:proto.String("video/mp4"),
  ContextInfo:&waE2E.ContextInfo{StanzaID:proto.String(j.id),Participant:proto.String(j.sender.String()),QuotedMessage:j.msg},
 }}
 _,e=cli.SendMessage(ctx,group,m)
 if e!=nil{log.Print("Envio incerto; conferir manualmente");return}
 if l.transition(j.id,"sending","sent"){log.Print("Vídeo enviado com citação")}
}
func run() error {
 syscall.Umask(0077)
 ctx,cancel:=signal.NotifyContext(context.Background(),os.Interrupt,syscall.SIGTERM);defer cancel()
 base,e:=os.UserConfigDir();if e!=nil{return e};if x:=os.Getenv("WVR_NATIVE_DATA");x!=""{base=x}else{base=filepath.Join(base,"wvr-native-go")}
 if e=os.MkdirAll(base,0700);e!=nil{return e}
 lock,e:=os.OpenFile(filepath.Join(base,"lock"),os.O_CREATE|os.O_RDWR,0600);if e!=nil{return e};defer lock.Close()
 if e=syscall.Flock(int(lock.Fd()),syscall.LOCK_EX|syscall.LOCK_NB);e!=nil{return errors.New("Instância Go já em execução")}
 groupText:=os.Getenv("WVR_GROUP");send:=os.Getenv("WVR_SEND")=="1"
 var group types.JID
 if groupText!=""{group,e=types.ParseJID(groupText);if e!=nil||group.Server!=types.GroupServer{return errors.New("WVR_GROUP deve ser um JID de grupo válido")}}
 if send&&groupText==""{return errors.New("Defina WVR_GROUP antes de habilitar envio")}
 sum:=sha256.Sum256([]byte(groupText));l:=&ledger{dir:filepath.Join(base,"jobs",hex.EncodeToString(sum[:]))};if e=os.MkdirAll(l.dir,0700);e!=nil{return e}
 script:=os.Getenv("WVR_MEDIA_SCRIPT");if script==""{script="../shared/media.sh"};script,e=filepath.Abs(script);if e!=nil{return e}
 db,e:=sqlstore.New(ctx,"sqlite3","file:"+filepath.Join(base,"session.sqlite")+"?_foreign_keys=on&_busy_timeout=5000",nil);if e!=nil{return e};defer db.Close()
 device,e:=db.GetFirstDevice(ctx);if e!=nil{return e}
 cli:=whatsmeow.NewClient(device,nil);defer cli.Disconnect()
 q:=make(chan job,32);var connected atomic.Int64
 cli.AddEventHandler(func(event any){
  switch v:=event.(type){
  case *events.Connected: connected.Store(time.Now().Unix());log.Print("Conectado (Go)")
  case *events.Disconnected: connected.Store(0);log.Print("Desconectado")
  case *events.Message:
   if !v.Info.IsGroup||v.Message==nil{return}
   if groupText==""{log.Printf("Grupo observado: %s",v.Info.Chat);return}
   if v.Info.Chat!=group{return}
   if v.Info.IsFromMe {
    if c:=v.Message.GetVideoMessage().GetContextInfo();c!=nil&&c.GetStanzaID()!=""&&(c.GetRemoteJID()==""||c.GetRemoteJID()==groupText){_ = l.update(c.GetStanzaID(),"manual")}
    return
   }
   if p:=v.Message.GetProtocolMessage();p!=nil{if id:=p.GetKey().GetID();id!=""{_ = l.update(id,"invalidated")};return}
   if !send||v.IsEdit||v.IsViewOnce||v.SourceWebMsg!=nil||connected.Load()==0||v.Info.Timestamp.Unix()<=connected.Load()||v.Info.Sender.IsEmpty()||v.Info.ID==""{return}
   text:=v.Message.GetConversation();if text==""{text=v.Message.GetExtendedTextMessage().GetText()}
   link:=singleLink(text);if link==""{return}
   if !l.reserve(v.Info.ID){return}
   select{case q<-job{v.Info.ID,link,v.Info.Sender,proto.Clone(v.Message).(*waE2E.Message)}:default:_=l.update(v.Info.ID,"review")}
  }
 })
 if device.ID==nil {
  qr,e:=cli.GetQRChannel(ctx);if e!=nil{return e};if e=cli.Connect();e!=nil{return e}
  go func(){for item:=range qr{if item.Event=="code"{if code,e:=qrcode.New(item.Code,qrcode.Medium);e==nil{fmt.Println(code.ToSmallString(false))}}else{log.Printf("Vinculação: %s",item.Event)}}}()
 }else if e=cli.Connect();e!=nil{return e}
 log.Printf("Modo envio: %t; ciclo local: 60s",send)
 tick:=time.NewTicker(60*time.Second);defer tick.Stop()
 for{select{case <-ctx.Done():return nil;case <-tick.C:
  n:=len(q);for i:=0;i<n;i++{if ctx.Err()!=nil{return nil};process(ctx,cli,group,l,<-q,script)}
 }}
}
func main(){if e:=run();e!=nil{log.Fatal(e)}}
