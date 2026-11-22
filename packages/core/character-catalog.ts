import type { DesktopItem, DesktopState, PublishedEvent, Snapshot } from '../contracts/index.ts'
import finalOutfitContent from '../../resources/builtin-events/outfits.json'
export type CharacterOutfit={id:string;name:string;series:string;description:string;cover:string;portrait:string;decor:string;dailyNames:readonly string[];eventIds:readonly string[];/** User outfits: whose they are. */owner?:string}
// Product-authored wardrobe. Generated portrait assets are presentation art, not playable media.
const authoredCharacterOutfits:readonly CharacterOutfit[] = [{id:'original-4k-v1',name:'默认皮肤',series:'日常',description:'从最初的相遇，开始今天的陪伴。',cover:'original4k-cover.png',portrait:'original4k-pose.png',decor:'original4k-decor.svg',dailyNames:[],eventIds:[]},{
 id:'shirt-v1',name:'衬衣',series:'日常',description:'把喜欢的小事，收进今天。',cover:'shirt-cover.png',portrait:'shirt-pose.png',decor:'shirt-decor.png',
 dailyNames:['沙发小憩','午后时光','和你相伴'],
 eventIds:['8f7330c1-6669-45c4-b5bf-4fa35ac0d3c3','50cae988-7b70-441d-9484-e08df837dd59','39550603-81b5-4566-8dc7-18a7b77bda54']
},{id:'sport-v1',name:'轻运动',series:'运动',description:'好天气，值得出门一趟。',cover:'sport-cover.png',portrait:'sport-pose.png',decor:'sport-decor.png',dailyNames:[],eventIds:[]},
 {id:'evening-v1',name:'夜读',series:'日常',description:'留一段安静的时间，慢慢读完这一页。',cover:'evening-cover.png',portrait:'evening-pose.png',decor:'evening-decor.png',dailyNames:[],eventIds:[]},
 {id:'academy-v1',name:'晴日学园',series:'学院',description:'把好奇心装进书包，去遇见新的故事。',cover:'academy-cover.png',portrait:'academy-pose.png',decor:'academy-decor.png',dailyNames:['沙发小憩','午后时光','和你相伴'],eventIds:['6955a630-1138-4cf6-8f6f-20c4373d64e6','469a2191-1100-4585-8ebf-128d3bbfd8f0','bafaf017-731d-4eaa-961b-322dbd311153']},
 {id:'forest-v1',name:'森野漫游',series:'户外',description:'沿着林间的小路，走进一整片绿色。',cover:'forest-cover.png',portrait:'forest-pose.png',decor:'forest-decor.png',dailyNames:['午后时光','沙发小憩'],eventIds:['ce5bb939-4d11-4935-8098-fca55d509658','5223359e-3772-4c02-8df9-3b6c6629842d']},
 {id:'cyber-v1',name:'像素漫游',series:'机能',description:'今天的冒险，从按下开始键出发。',cover:'cyber-cover.png',portrait:'cyber-pose.png',decor:'cyber-decor.png',dailyNames:[],eventIds:[]},
 {id:'sailor-v1',name:'海盐微风',series:'海边',description:'把风装进口袋，带一点海边的轻快回来。',cover:'sailor-cover.png',portrait:'sailor-pose.png',decor:'sailor-decor.png',dailyNames:[],eventIds:[]},
 {id:'hanfu-v1',name:'青竹听风',series:'国风',description:'竹影摇晃，听风把日子放慢。',cover:'hanfu-cover.png',portrait:'hanfu-pose.png',decor:'hanfu-decor.png',dailyNames:[],eventIds:[]},
 {id:'retro-v1',name:'旧街来信',series:'复古',description:'拐进熟悉的街角，收一封迟来的信。',cover:'retro-cover.png',portrait:'retro-pose.png',decor:'retro-decor.png',dailyNames:['午后时光','沙发小憩'],eventIds:['baacd684-471d-4268-84d0-5d279f48b4df','54d1cdf1-2cfd-40b6-a04d-b63200ff2b16']},
 {id:'winter-v1',name:'初雪来访',series:'冬日',description:'围好围巾，等第一场雪轻轻落下。',cover:'winter-cover.png',portrait:'winter-pose.png',decor:'winter-decor.png',dailyNames:['午后时光'],eventIds:['4628c1bb-4223-4399-99f3-8f62914e9ec3']},
 {id:'garden-v1',name:'花间来客',series:'田园',description:'路过花园，也把好心情带给你。',cover:'garden-cover.png',portrait:'garden-pose.png',decor:'garden-decor.png',dailyNames:[],eventIds:[]},
 {id:'starlight-v1',name:'星夜旅人',series:'幻想',description:'沿着星图，去找夜空里的下一站。',cover:'starlight-cover.png',portrait:'starlight-pose.png',decor:'starlight-decor.png',dailyNames:[],eventIds:[]},
 {"id":"cafe-v1","name":"拿铁午后","series":"日常","description":"给忙碌留个空位，和你喝杯咖啡。","cover":"cafe-cover.png","portrait":"cafe-pose.png","decor":"cafe-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"rain-v1","name":"晴雨漫步","series":"户外","description":"雨点敲响前奏，出门收集好心情。","cover":"rain-cover.png","portrait":"rain-pose.png","decor":"rain-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"denim-v1","name":"蓝调假日","series":"日常","description":"换上轻松的蓝，走一条没走过的路。","cover":"denim-cover.png","portrait":"denim-pose.png","decor":"denim-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"artist-v1","name":"调色日记","series":"艺术","description":"把今天的颜色，留在下一幅画里。","cover":"artist-cover.png","portrait":"artist-pose.png","decor":"artist-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"baker-v1","name":"麦香清晨","series":"日常","description":"早晨的第一份温暖，刚刚出炉。","cover":"baker-cover.png","portrait":"baker-pose.png","decor":"baker-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"detective-v1","name":"迷雾线索","series":"复古","description":"街角留下的小谜题，等你一起解开。","cover":"detective-cover.png","portrait":"detective-pose.png","decor":"detective-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"pilot-v1","name":"云端邮差","series":"旅行","description":"带着一封问候，飞过晴空与云海。","cover":"pilot-cover.png","portrait":"pilot-pose.png","decor":"pilot-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"astronaut-v1","name":"月面来信","series":"科幻","description":"绕过一圈月亮，把星光寄给你。","cover":"astronaut-cover.png","portrait":"astronaut-pose.png","decor":"astronaut-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"mechanic-v1","name":"齿轮工坊","series":"机能","description":"拧好最后一颗螺丝，让灵感转起来。","cover":"mechanic-cover.png","portrait":"mechanic-pose.png","decor":"mechanic-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"wuxia-v1","name":"流云行旅","series":"国风","description":"袖间一缕清风，山川都在路上。","cover":"wuxia-cover.png","portrait":"wuxia-pose.png","decor":"wuxia-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"yukata-v1","name":"花火之约","series":"和风","description":"晚风穿过灯火，等一场夏夜相逢。","cover":"yukata-cover.png","portrait":"yukata-pose.png","decor":"yukata-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"gothic-v1","name":"蔷薇夜曲","series":"哥特","description":"夜色安静下来，蔷薇写完最后一行。","cover":"gothic-cover.png","portrait":"gothic-pose.png","decor":"gothic-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"symphony-v1","name":"月光乐章","series":"礼服","description":"把想说的话，弹成一首温柔的曲。","cover":"symphony-cover.png","portrait":"symphony-pose.png","decor":"symphony-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"tennis-v1","name":"薄荷发球","series":"运动","description":"阳光正好，再来一回合吧。","cover":"tennis-cover.png","portrait":"tennis-pose.png","decor":"tennis-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"skater-v1","name":"街角节拍","series":"街头","description":"踩着喜欢的节拍，拐进热闹的街角。","cover":"skater-cover.png","portrait":"skater-pose.png","decor":"skater-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"safari-v1","name":"沙丘旅记","series":"旅行","description":"风翻过沙丘，下一站藏在地图里。","cover":"safari-cover.png","portrait":"safari-pose.png","decor":"safari-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"pajama-v1","name":"晚安云朵","series":"居家","description":"把一天轻轻放下，做个软软的梦。","cover":"pajama-cover.png","portrait":"pajama-pose.png","decor":"pajama-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"festival-v1","name":"灯下新岁","series":"节庆","description":"灯火点亮新年，把好运带到你身边。","cover":"festival-cover.png","portrait":"festival-pose.png","decor":"festival-decor.png","dailyNames":["午后时光","沙发小憩"],"eventIds":["62be1583-3ee9-4455-9781-877225b94e73","faf86306-8b0b-4200-9e0e-68a0f36ce903"]},
 {"id":"fairy-v1","name":"晨露精灵","series":"幻想","description":"叶尖的第一颗露珠，藏着清晨的问候。","cover":"fairy-cover.png","portrait":"fairy-pose.png","decor":"fairy-decor.png","dailyNames":["午后时光","沙发小憩"],"eventIds":["964c4736-eb1a-4934-8c29-f2e012f185b4","2e16b94a-6124-42c4-b124-c1178ec831ba"]},
 {"id":"witch-v1","name":"月影茶会","series":"幻想","description":"茶香升起的时候，月亮也来做客。","cover":"witch-cover.png","portrait":"witch-pose.png","decor":"witch-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"knight-v1","name":"白银守护","series":"幻想","description":"与你同行，平凡的路也值得守护。","cover":"knight-cover.png","portrait":"knight-pose.png","decor":"knight-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"steampunk-v1","name":"铜色时针","series":"复古","description":"轻轻拨动齿轮，把好时光留久一点。","cover":"steampunk-cover.png","portrait":"steampunk-pose.png","decor":"steampunk-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"idol-v1","name":"桃色音符","series":"舞台","description":"把喜欢唱给你听，今天也要闪亮。","cover":"idol-cover.png","portrait":"idol-pose.png","decor":"idol-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"magician-v1","name":"纸牌奇遇","series":"舞台","description":"猜猜看，下一张会是什么惊喜。","cover":"magician-cover.png","portrait":"magician-pose.png","decor":"magician-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"ballet-v1","name":"练习序曲","series":"舞蹈","description":"从一个小小的步子，开始今天的练习。","cover":"ballet-cover.png","portrait":"ballet-pose.png","decor":"ballet-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"ski-v1","name":"雪山晴空","series":"运动","description":"把清澈的蓝天，装进滑过的雪线。","cover":"ski-cover.png","portrait":"ski-pose.png","decor":"ski-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"badminton-v1","name":"轻羽时刻","series":"运动","description":"一片轻羽飞起，烦恼也跟着远一点。","cover":"badminton-cover.png","portrait":"badminton-pose.png","decor":"badminton-decor.png","dailyNames":["午后时光","沙发小憩"],"eventIds":["7d09ace6-f29d-49f0-9f0c-3873ede7cafe","b697d3d9-2223-49ce-9492-d1eaa5d28672"]},
 {"id":"baseball-v1","name":"晴空主场","series":"运动","description":"今天的好心情，就从这一球开始。","cover":"baseball-cover.png","portrait":"baseball-pose.png","decor":"baseball-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"cycling-v1","name":"城市骑行","series":"运动","description":"沿着风的方向，绕城市慢慢一圈。","cover":"cycling-cover.png","portrait":"cycling-pose.png","decor":"cycling-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"chef-v1","name":"小厨物语","series":"日常","description":"认真做一顿饭，把温暖端到桌前。","cover":"chef-cover.png","portrait":"chef-pose.png","decor":"chef-decor.png","dailyNames":["午后时光"],"eventIds":["fafdc4ee-9c2e-4b44-9b67-a600ccf72771"]},
 {"id":"florist-v1","name":"花房手记","series":"田园","description":"给今天选一束花，给明天留一点期待。","cover":"florist-cover.png","portrait":"florist-pose.png","decor":"florist-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"librarian-v1","name":"书页微光","series":"学院","description":"书架之间，总有一页为你留着。","cover":"librarian-cover.png","portrait":"librarian-pose.png","decor":"librarian-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"captain-v1","name":"远洋航线","series":"海边","description":"新的航线，通向一片更蓝的海。","cover":"captain-cover.png","portrait":"captain-pose.png","decor":"captain-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"marine-v1","name":"珊瑚假期","series":"海边","description":"捡一枚贝壳，把假期的风带回家。","cover":"marine-cover.png","portrait":"marine-pose.png","decor":"marine-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"ranger-v1","name":"萤火巡林","series":"户外","description":"跟着微小的光，走进安静的森林。","cover":"ranger-cover.png","portrait":"ranger-pose.png","decor":"ranger-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"equestrian-v1","name":"马场清风","series":"户外","description":"听风越过草场，让脚步从容一点。","cover":"equestrian-cover.png","portrait":"equestrian-pose.png","decor":"equestrian-decor.png","dailyNames":["午后时光","沙发小憩"],"eventIds":["1dbee0df-b385-4a79-a9ca-36635486e5af","3d986d1e-6782-4767-8530-350af9e83793"]},
 {"id":"photographer-v1","name":"光影漫游","series":"旅行","description":"按下快门，把路上的喜欢留住。","cover":"photographer-cover.png","portrait":"photographer-pose.png","decor":"photographer-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"chess-v1","name":"黑白棋局","series":"礼服","description":"走出下一步之前，先对你笑一笑。","cover":"chess-cover.png","portrait":"chess-pose.png","decor":"chess-decor.png","dailyNames":["午后时光"],"eventIds":["2b8a844e-17ae-4098-a76d-7f51bcd1f0a8"]},
 {"id":"victorian-v1","name":"午后茶信","series":"复古","description":"把一封慢慢写的信，留给闲适的午后。","cover":"victorian-cover.png","portrait":"victorian-pose.png","decor":"victorian-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"qipao-v1","name":"玉兰小径","series":"国风","description":"玉兰开过的路口，风也温柔几分。","cover":"qipao-cover.png","portrait":"qipao-pose.png","decor":"qipao-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"lotus-v1","name":"荷风小筑","series":"国风","description":"荷叶轻摇，夏日就在这阵风里。","cover":"lotus-cover.png","portrait":"lotus-pose.png","decor":"lotus-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"dunhuang-v1","name":"流沙回响","series":"国风","description":"色彩越过时光，轻轻落在衣袖上。","cover":"dunhuang-cover.png","portrait":"dunhuang-pose.png","decor":"dunhuang-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"racer-v1","name":"极速信号","series":"机能","description":"出发的信号亮起，带着勇气向前。","cover":"racer-cover.png","portrait":"racer-pose.png","decor":"racer-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"synth-v1","name":"紫电频道","series":"机能","description":"调到喜欢的频率，和世界轻轻对拍。","cover":"synth-cover.png","portrait":"synth-pose.png","decor":"synth-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"neko-v1","name":"猫耳电台","series":"二次元","description":"今天的心情频道，正在为你播放。","cover":"neko-cover.png","portrait":"neko-pose.png","decor":"neko-decor.png","dailyNames":["午后时光","沙发小憩"],"eventIds":["04e80df1-32cd-4806-a691-f5bf191556b9","baf7a3d6-4d28-4079-9d2e-4c259408d46b"]},
 {"id":"rabbit-v1","name":"奶糖来访","series":"二次元","description":"带一点软软的甜，来敲你的门。","cover":"rabbit-cover.png","portrait":"rabbit-pose.png","decor":"rabbit-decor.png","dailyNames":["午后时光"],"eventIds":["3d845454-bc95-4ce5-a4aa-6c914b2cd5e2"]},
 {"id":"sakura-v1","name":"樱色来信","series":"和风","description":"把春天折进信里，送到你手边。","cover":"sakura-cover.png","portrait":"sakura-pose.png","decor":"sakura-decor.png","dailyNames":[],"eventIds":[]},
 {"id":"christmas-v1","name":"冬夜礼物","series":"节庆","description":"把心意系好蝴蝶结，送给这个冬天。","cover":"christmas-cover.png","portrait":"christmas-pose.png","decor":"christmas-decor.png","dailyNames":[],"eventIds":[]}]
export const characterOutfits:readonly CharacterOutfit[]=authoredCharacterOutfits.map(outfit=>({...outfit,...(finalOutfitContent as Record<string,{dailyNames:string[];eventIds:string[]}>)[outfit.id]}))
// Developer-selected on 2026-10-08 from the current dev favorites. Personal favorites do not change this collection.
export const visibleCharacterOutfitIds:readonly string[] = ['original-4k-v1','shirt-v1','academy-v1','forest-v1','retro-v1','winter-v1','festival-v1','fairy-v1','badminton-v1','chef-v1','equestrian-v1','chess-v1','neko-v1','rabbit-v1']
export const visibleCharacterOutfits:readonly CharacterOutfit[] = characterOutfits.filter(o=>visibleCharacterOutfitIds.includes(o.id))

export function outfitForItem(state:DesktopState,item:DesktopItem,published:PublishedEvent[]):string|null{
 const assigned=state.outfitAssignments?.find(a=>a.item.kind===item.kind&&a.item.id===item.id)
 if(assigned)return assigned.outfitId
 for(const outfit of characterOutfits){if(item.kind==='event'&&outfit.eventIds.includes(item.id))return outfit.id
  if(item.kind==='asset'&&published.some(r=>outfit.eventIds.includes(r.spec.id)&&(r.spec.videoClips?r.spec.videoClips.some(c=>c.assetId===item.id):r.spec.assetId===item.id)))return outfit.id
 }
 return null
}
export function outfitContent(snapshot:Snapshot,outfitId:string){
 return {assets:snapshot.assets.filter(a=>a.kind!=='audio'&&outfitForItem(snapshot.desktop,{kind:'asset',id:a.id},snapshot.published)===outfitId),published:snapshot.published.filter((r,i,all)=>all.findIndex(v=>v.spec.id===r.spec.id)===i&&outfitForItem(snapshot.desktop,{kind:'event',id:r.spec.id},snapshot.published)===outfitId)}
}

// ---------- outfits the user added ----------
/** User outfits live in DesktopState.customOutfits; both processes mirror them into characterOutfits. */
export type CustomOutfitRecord={id:string;name:string;assetId:string;characterId?:string}
export const customOutfitSeries='我的装扮'
export const isCustomOutfit=(outfit:{id:string})=>outfit.id.startsWith('custom-')
const builtInOutfitCount=characterOutfits.length
/** Mirror the saved user outfits into the shared catalog; url gives the picture's address (renderer only). */
export function syncCustomOutfits(list:readonly CustomOutfitRecord[],url:(assetId:string)=>string=()=>''){
 const outfits=characterOutfits as CharacterOutfit[]
 outfits.splice(builtInOutfitCount)
 for(const c of list){const picture=url(c.assetId);outfits.push({owner:c.characterId||'tuling',id:c.id,name:c.name,series:customOutfitSeries,description:'',cover:picture,portrait:picture,decor:picture,dailyNames:[],eventIds:[]})}
}
/** What the wardrobe shows for a character: 图零零's curated outfits and the ones added for her, or another character's own. */
export const wardrobeOutfits=(character='tuling'):CharacterOutfit[]=>[...(character==='tuling'?visibleCharacterOutfits:[]),...characterOutfits.filter(o=>isCustomOutfit(o)&&(o.owner||'tuling')===character)]
/**
 * R027: 猜拳 and 打碟 are 图零零's (user 11-21: 「这个有，只不过写死，用图零零形象」). An outfit of the user's own
 * (custom-…) has no such videos, so 图零零's default skin plays them; her built-in outfits use their own.
 */
export function tulingStageOutfit(outfitId:string|null|undefined):CharacterOutfit|undefined{
  if(!outfitId)return undefined
  const own=visibleCharacterOutfits.find(o=>o.id===outfitId)
  if(own)return own
  return isCustomOutfit({id:outfitId})?visibleCharacterOutfits.find(o=>o.id==='original-4k-v1')??visibleCharacterOutfits[0]:undefined
}
