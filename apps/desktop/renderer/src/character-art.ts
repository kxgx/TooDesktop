import type { CharacterOutfit } from '../../../../packages/core/character-catalog.ts'
import covers from '../../../../resources/characters/cover-layout.json'
import defaultArt from '../../../../resources/characters/original-4k-20261109-art.json'

// Build-owned URLs; no paths from the renderer or user media enter this catalog.
const bundled = import.meta.glob('../../../../resources/characters/outfits/collection-*/*.{png,svg}', { eager: true, query: '?url', import: 'default' }) as Record<string, string>
const urls = Object.fromEntries(Object.entries(bundled).map(([path, url]) => [path.split('/').pop()!, url]))
const versions:Record<string,string>={...Object.fromEntries(Object.entries(covers).map(([file,info])=>[file,info.sha256])),...Object.fromEntries(defaultArt.assets.map(asset=>[asset.file,asset.sha256]))}
// 图零零's outfit pictures are not part of the open-source repository. Without them an outfit shows a neutral placeholder
// figure (the outfit still works: its videos, playlists and screens are the user's own).
const placeholderFigure=`data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="600" height="1360" viewBox="0 0 600 1360"><g fill="#c9b8c4" fill-opacity="0.55"><circle cx="300" cy="230" r="150"/><rect x="130" y="420" width="340" height="520" rx="90"/><rect x="190" y="900" width="90" height="420" rx="40"/><rect x="320" y="900" width="90" height="420" rx="40"/></g></svg>')}`
const placeholderDecor=`data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>')}`
/** Whether this build has the outfit's own picture. */
export const hasCharacterArt=(file:string)=>!!urls[file]
const versioned=(file:string)=>!urls[file]?placeholderFigure:versions[file]?`${urls[file]}${urls[file].includes('?')?'&':'?'}v=${versions[file]}`:urls[file]
// Outfits the user added carry their picture's library URL instead of a bundled file name.
const own = (outfit: CharacterOutfit) => outfit.id.startsWith('custom-')
export const characterArt = (outfit: CharacterOutfit) => own(outfit) ? { cover: outfit.cover, pose: outfit.portrait, decor: outfit.decor } : ({ cover: versioned(outfit.cover), pose: versioned(outfit.portrait), decor: urls[outfit.decor] ?? placeholderDecor })

// Fit the actual person, rather than the differently padded source canvases.
// The shared .44 frame leaves room for the widest visible cover's hands/clothes.
export function characterCoverStyle(outfit:CharacterOutfit){
 const b=(covers as Record<string,{width:number;height:number;x:number;y:number;bodyWidth:number;bodyHeight:number}>)[outfit.cover]
 if(!b||!hasCharacterArt(outfit.cover))return {width:'100%',height:'100%',left:'0%',top:'0%',objectFit:'contain' as const}
 const width=b.width/b.height/.44/b.bodyHeight*100,height=100/b.bodyHeight
 return {width:width+'%',height:height+'%',left:(50-(b.x+b.bodyWidth/2)*width)+'%',top:(-b.y*height)+'%'}
}
