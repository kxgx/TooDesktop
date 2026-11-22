import{basename,dirname,resolve}from'node:path'
// Saved layout records can survive closewp after every player has exited.
// Directory existence says nothing about whether its player is still alive.
export function closedOutfitLayout(layout:unknown,library:string,playersPresent:boolean){
 if(playersPresent||!Array.isArray(layout)||!layout.length)return false
 const root=resolve(library,'wallpapers').toLowerCase()
 return layout.every(row=>{const path=row&&typeof row==='object'&&'LivelyInfoPath'in row?row.LivelyInfoPath:undefined;return typeof path==='string'&&dirname(resolve(path)).toLowerCase()===root&&/^too-desktop-outfit-[a-f0-9-]{36}$/i.test(basename(path))})
}
