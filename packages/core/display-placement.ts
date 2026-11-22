import type { WallpaperDisplay, WallpaperFit } from '../contracts/index.ts'
export type Rect={x:number;y:number;width:number;height:number}
export function screenBounds(display:WallpaperDisplay):Rect{return display.physicalBounds||display.bounds}
export function displayMap(displays:WallpaperDisplay[],width=900,height=300){
 const boxes=displays.map(screenBounds),left=Math.min(0,...boxes.map(b=>b.x)),top=Math.min(0,...boxes.map(b=>b.y)),right=Math.max(1,...boxes.map(b=>b.x+b.width)),bottom=Math.max(1,...boxes.map(b=>b.y+b.height))
 const bounds={x:left,y:top,width:right-left,height:bottom-top},scale=Math.min((width-48)/bounds.width,(height-48)/bounds.height),offset={x:(width-bounds.width*scale)/2,y:(height-bounds.height*scale)/2}
 const project=(r:Rect):Rect=>({x:offset.x+(r.x-left)*scale,y:offset.y+(r.y-top)*scale,width:r.width*scale,height:r.height*scale})
 return {bounds,scale,project,screens:displays.map(display=>({display,bounds:screenBounds(display),frame:project(screenBounds(display))}))}
}
export function fitWallpaper(source:{width:number;height:number},target:Rect,fit:WallpaperFit):Rect{
 const scale=fit==='center'?1:fit==='cover'?Math.max(target.width/source.width,target.height/source.height):Math.min(target.width/source.width,target.height/source.height)
 const width=fit==='stretch'?target.width:source.width*scale,height=fit==='stretch'?target.height:source.height*scale
 return {x:target.x+(target.width-width)/2,y:target.y+(target.height-height)/2,width,height}
}
