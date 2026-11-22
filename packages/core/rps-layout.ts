type Rect={x:number;y:number;width:number;height:number}
// DIP geometry, clamped so the authenticated native desktop child stays <=2048px.
export function rpsControlsBounds(area:Rect,scale=1):Rect{
 // The source's face and throws occupy the centre. Keep landscape controls in
 // the left outer fifth; portrait cover crops have no side margin, so dock above.
 const portrait=area.width/area.height<1.25,margin=Math.min(20,area.width/16,area.height/16)
 const width=Math.max(1,Math.floor(Math.min(portrait?620:Math.min(252,area.width*.2),area.width-margin*2,2048/scale)))
 const height=Math.max(1,Math.floor(Math.min(portrait?148:336,area.height-margin*2,2048/scale)))
 return{x:Math.round(area.x+(portrait?(area.width-width)/2:margin)),y:Math.round(area.y+(portrait?margin:(area.height-height)/2)),width,height}
}

// Match the four CSS radii at the HWND level as well as in Chromium. A rounded
// bitmap alone can leave rectangular compositor corners after desktop parenting.
export function rpsControlsShape(width:number,height:number):Rect[]{
 const scale=Math.min(1,width/36,height/36),[tl,tr,br,bl]=[18,18,18,18].map(r=>r*scale),rows:Rect[]=[]
 const inset=(y:number,r:number)=>y>=r?0:r-Math.sqrt(Math.max(0,r*r-(r-y-.5)**2))
 for(let y=0;y<height;y++){
  const left=Math.floor(Math.max(inset(y,tl),inset(height-1-y,bl))),right=Math.ceil(width-Math.max(inset(y,tr),inset(height-1-y,br)))
  const last=rows.at(-1)
  if(last&&last.x===left&&last.width===right-left)last.height++
  else rows.push({x:left,y,width:right-left,height:1})
 }
 return rows
}
