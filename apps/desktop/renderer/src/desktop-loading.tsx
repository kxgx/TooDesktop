import { useEffect, type CSSProperties } from 'react'
import logo from '../../../../resources/branding/icon-128.png'
import './desktop-loading.css'

export function DesktopLoading({ style }: { style?: CSSProperties }) {
  return <div className="desktop-loading" style={style} role="status" aria-label="正在加载桌面">
    <div className="desktop-loading-brand"><img src={logo} alt=""/><span>TooDesktop</span></div>
    <div className="desktop-loading-progress"><i/></div>
    <span className="desktop-loading-caption">正在准备桌面</span>
  </div>
}

export function DesktopLoadingSurface() {
  useEffect(() => {
    document.body.classList.add('media-surface')
    document.documentElement.classList.add('media-surface')
    let active = true, frame = 0
    // Do not reveal an empty Chromium surface before the actual logo is decoded/painted.
    const img = document.querySelector<HTMLImageElement>('.desktop-loading img')!
    void img.decode().then(() => {
      frame = requestAnimationFrame(() => { frame = requestAnimationFrame(() => { if (active) window.too.media({type:'ready'}) }) })
    }).catch(error => { if (active) window.too.media({type:'error',error:String(error)}) })
    return () => { active = false; cancelAnimationFrame(frame) }
  }, [])
  return <DesktopLoading/>
}
