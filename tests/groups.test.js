import test from 'node:test';
import assert from 'node:assert/strict';
import {listGroups,groupName} from '../src/groups.js';
const group=(id,name)=>({isGroup:true,id:{_serialized:id},name});
test('listagem aceita nomes ausentes e descarta entradas inválidas',()=>{
  const result=listGroups([group('z@g.us','Zebra'),group('a@g.us',undefined),group('b@g.us',null),group('c@g.us','  '),group('d@g.us',123),group('e@g.us','Amigos'),{isGroup:true},null,{isGroup:false,id:{_serialized:'x'},name:'Contato'}]);
  assert.equal(result.length,6);
  assert.equal(result[0].name,'Amigos');
  assert.equal(result.at(-1).name,'Zebra');
  for(const id of ['a','b','c','d']) assert.equal(result.find(g=>g.id===`${id}@g.us`).name,`Grupo sem nome (${id}@g.us)`);
});
test('nome autorizado é preservado durante sincronização e nomes válidos têm prioridade',()=>{
  const saved={group:'a@g.us',name:'Grupo autorizado'};
  assert.equal(groupName(group('a@g.us',undefined),saved),'Grupo autorizado');
  assert.equal(groupName(group('a@g.us','Novo nome'),saved),'Novo nome');
  assert.equal(listGroups([group('a@g.us','Nome real'),group('a@g.us',undefined)],saved)[0].name,'Nome real');
  assert.equal(listGroups([group('a@g.us',undefined),group('a@g.us','Nome real')],saved).length,1);
  assert.equal(groupName(group('b@g.us',undefined),saved),'Grupo sem nome (b@g.us)');
});
