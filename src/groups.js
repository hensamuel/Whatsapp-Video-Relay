// Os metadados de alguns grupos podem ainda não estar disponíveis na sincronização.
export function groupName(chat, saved = {}) {
  const id = chat?.id?._serialized;
  const name = typeof chat?.name === 'string' ? chat.name.trim() : '';
  const previous = id && id === saved.group && typeof saved.name === 'string' ? saved.name.trim() : '';
  return name || previous || `Grupo sem nome (${id || 'ID indisponível'})`;
}

export function listGroups(chats, saved = {}) {
  const groups = new Map();
  for (const chat of chats) {
    const id = chat?.id?._serialized;
    if (!chat?.isGroup || typeof id !== 'string' || !id.trim()) continue;
    if (!groups.has(id) || (typeof chat.name === 'string' && chat.name.trim())) {
      groups.set(id, {id, name: groupName(chat, saved)});
    }
  }
  return [...groups.values()].sort((a, b) => a.name.localeCompare(b.name, 'pt-BR') || a.id.localeCompare(b.id));
}
