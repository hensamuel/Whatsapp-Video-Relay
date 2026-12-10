package main
import "testing"
func TestLinks(t *testing.T){
 for _,s:=range []string{"https://instagram.com/reel/1","https://fb.watch/abc","https://www.threads.net/a","https://vm.tiktok.com/x"}{if singleLink(s)!=s{t.Fatal(s)}}
 for _,s:=range []string{"https://instagram.com.evil/a","https://instagram.com@evil/a","https://fb.watch/a https://tiktok.com/b"}{if singleLink(s)!=""{t.Fatal(s)}}
}
func TestLedger(t *testing.T){l:=&ledger{dir:t.TempDir()};if !l.reserve("1")||l.reserve("1"){t.Fatal("reserva duplicada")};if !l.transition("1","queued","sending"){t.Fatal("transição")};if e:=l.update("1","manual");e!=nil{t.Fatal(e)};if l.transition("1","sending","sent")||l.reserve("1"){t.Fatal("reenvio")}}
