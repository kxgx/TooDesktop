import * as THREE from 'three'
import { characterOutfits } from '../../../../packages/core/character-catalog.ts'
import layoutData from '../../../../resources/characters/wardrobe-layout.json'
import logoUrl from '../../../../resources/branding/icon-256.png'
import { characterArt } from './character-art.ts'
import { WardrobeCache } from './wardrobe-cache.ts'
import { wardrobeStyle, paintWardrobePattern } from './wardrobe-style.ts'
import type { WardrobeMotion } from './wardrobe-motion.ts'

type Crop = { x: number; y: number; width: number; height: number; aspect: number }
type Layout = { upperRight: number; lowerLeft: number; props: Crop[] }
type OutfitTextures = { pose: THREE.Texture; upper?: THREE.Texture; lower?: THREE.Texture; layout?: Layout }
const layouts: Record<string, Layout> = layoutData
const radians = THREE.MathUtils.degToRad
const aborted = () => new DOMException('Wardrobe asset load superseded', 'AbortError')

function loadImage(url: string, signal: AbortSignal): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) { reject(aborted()); return }
    const image = new Image()
    const clean = () => { image.onload = image.onerror = null; signal.removeEventListener('abort', cancel) }
    const cancel = () => { clean(); image.src = ''; reject(aborted()) }
    signal.addEventListener('abort', cancel, { once: true })
    // R061: the user's outfit pictures come from too-asset:// (CORS enabled); without this WebGL refuses them as tainted.
    if (/^too-asset:/.test(url)) image.crossOrigin = 'anonymous'
    image.onload = () => { clean(); resolve(image) }
    image.onerror = () => { clean(); reject(new Error('装扮图片读取失败，请重试')) }
    image.src = url
  })
}

function plate(width: number, height: number, depth: number, bevel: number, cut: number) {
  const x = width / 2, y = height / 2, shape = new THREE.Shape()
  shape.moveTo(-x + cut, -y); shape.lineTo(x - cut, -y); shape.lineTo(x, -y + cut)
  shape.lineTo(x, y - cut); shape.lineTo(x - cut, y); shape.lineTo(-x + cut, y)
  shape.lineTo(-x, y - cut); shape.lineTo(-x, -y + cut); shape.closePath()
  const geometry = new THREE.ExtrudeGeometry(shape, { depth, bevelEnabled: true, bevelSize: bevel, bevelThickness: bevel, bevelSegments: 1, steps: 1 }).translate(0, 0, -depth / 2)
  const position = geometry.attributes.position, uv = geometry.attributes.uv
  for (let i = 0; i < position.count; i++) uv.setXY(i, position.getX(i) / width + .5, position.getY(i) / height + .5)
  return geometry
}

/** Rendering adapter only. WardrobeMotion remains the single clock and selection owner. */
export class WardrobeScene {
  readonly renderer: THREE.WebGLRenderer
  readonly cache: WardrobeCache<OutfitTextures>
  private scene = new THREE.Scene()
  private camera = new THREE.PerspectiveCamera(30, 1, 1, 4000)
  private rig = new THREE.Group()
  private anchor = new THREE.Group()
  private world = new THREE.Group()
  private board = new THREE.Group()
  private abort = new AbortController()
  private closed = false
  private environment?: THREE.WebGLRenderTarget
  private logo?: HTMLImageElement
  private branding?: THREE.Texture
  private patternCanvas = document.createElement('canvas')
  private pattern = new THREE.CanvasTexture(this.patternCanvas)
  private logoMesh = new THREE.Mesh(new THREE.PlaneGeometry(176, 235), new THREE.MeshBasicMaterial({ transparent: true, depthWrite: false, toneMapped: false }))
  private front = new THREE.MeshStandardMaterial({ roughness: .68, metalness: .05, envMapIntensity: .4 })
  private back = new THREE.MeshStandardMaterial({ roughness: .56, metalness: .12, envMapIntensity: .4 })
  private edge = new THREE.MeshStandardMaterial({ roughness: .29, metalness: .65, envMapIntensity: .75 })
  private pink = new THREE.MeshStandardMaterial({ roughness: .45, metalness: .2 })
  private blue = new THREE.MeshStandardMaterial({ roughness: .45, metalness: .2 })
  private floor = new THREE.Mesh(new THREE.PlaneGeometry(1100, 700), new THREE.ShadowMaterial({ opacity: .065, depthWrite: false }))
  private person = this.imagePlane(22)
  private personBase = new Float32Array(this.person.geometry.attributes.position.array)
  private personWidth = 294
  private upper = this.imagePlane()
  private lower = this.imagePlane()
  private upperX = 132
  private lowerX = -127
  private id = ''
  private scale = 1
  private width = 1
  private height = 1
  private reserved = 0
  frames = 0
  lastRenderMs = 0

  constructor(private host: HTMLElement) {
    this.renderer = new THREE.WebGLRenderer({ alpha: true, antialias: true, powerPreference: 'low-power' })
    this.cache = new WardrobeCache((id, signal) => this.loadOutfit(id, signal), textures => this.releaseOutfit(textures))
    try {
      this.renderer.outputColorSpace = THREE.SRGBColorSpace
      this.renderer.shadowMap.enabled = true; this.renderer.shadowMap.type = THREE.VSMShadowMap
      this.renderer.domElement.setAttribute('aria-hidden', 'true')
      this.host.append(this.renderer.domElement)
      this.camera.position.z = 1100
      this.scene.add(this.rig); this.rig.add(this.anchor); this.anchor.add(this.world); this.world.add(this.board)
      this.board.rotation.z = radians(2)
      const solid = (geometry: THREE.BufferGeometry, material: THREE.Material, x = 0, y = 0, z = 0) => {
        const mesh = new THREE.Mesh(geometry, material); mesh.position.set(x, y, z)
        mesh.castShadow = mesh.receiveShadow = true; this.board.add(mesh)
      }
      solid(plate(208, 342, 11, 1.5, 5), this.edge)
      solid(plate(203, 337, .9, .55, 4), this.front, 0, 0, 6.8)
      solid(plate(203, 337, .9, .55, 4), this.back, 0, 0, -6.8)
      solid(new THREE.BoxGeometry(2.2, 88, 12), this.pink, -103.5, -101)
      solid(new THREE.BoxGeometry(28, 1.2, .7), this.blue, 74, 153, 8.2)
      solid(new THREE.BoxGeometry(28, 1.2, .7), this.blue, -74, 153, -8.2)
      this.patternCanvas.width = 512; this.patternCanvas.height = 850; this.pattern.colorSpace = THREE.SRGBColorSpace
      this.front.map = this.pattern
      this.logoMesh.rotation.y = Math.PI; this.logoMesh.position.z = -7.95; this.board.add(this.logoMesh)
      this.person.scale.set(294, 441, 1); this.world.add(this.person, this.upper, this.lower)
      this.floor.rotation.x = -Math.PI / 2; this.floor.receiveShadow = true; this.scene.add(this.floor)
      this.scene.add(new THREE.HemisphereLight(0xffffff, 0x8e929b, 1.25))
      const key = new THREE.DirectionalLight(0xffffff, 1.8)
      key.position.set(-220, 680, 580); key.castShadow = true; key.shadow.mapSize.set(512, 512)
      Object.assign(key.shadow.camera, { left: -360, right: 360, top: 360, bottom: -360, near: 1, far: 1700 })
      Object.assign(key.shadow, { normalBias: 1.2, bias: -.0003, radius: 5, blurSamples: 12 })
      this.scene.add(key)
      const fill = new THREE.DirectionalLight(0xffffff, .8); fill.position.set(450, 120, -450); this.scene.add(fill)
      this.buildEnvironment(); this.updateTheme(); this.resize()
    } catch (error) { this.dispose(); throw error }
  }
  get canvas() { return this.renderer.domElement }
  get outfit() { return this.id }
  async prepare() {
    this.logo = await loadImage(logoUrl, this.abort.signal)
    if (!this.closed) this.updateTheme()
  }
  private imagePlane(segments = 1) {
    const mesh = new THREE.Mesh(new THREE.PlaneGeometry(1, 1, segments > 1 ? 2 : 1, segments), new THREE.MeshBasicMaterial({ transparent: true, alphaTest: .025, depthWrite: true, toneMapped: false }))
    mesh.castShadow = true; mesh.visible = false
    mesh.customDepthMaterial = new THREE.MeshDepthMaterial({ depthPacking: THREE.RGBADepthPacking, alphaTest: .25 })
    return mesh
  }
  private texture(image: HTMLImageElement) {
    const texture = new THREE.Texture(image); texture.colorSpace = THREE.SRGBColorSpace
    texture.anisotropy = Math.min(4, this.renderer.capabilities.getMaxAnisotropy()); texture.needsUpdate = true
    return texture
  }
  private async loadOutfit(id: string, signal = this.abort.signal): Promise<OutfitTextures> {
    const outfit = characterOutfits.find(item => item.id === id)
    if (!outfit) throw new Error('未找到装扮')
    const art = characterArt(outfit)
    // R061: an outfit the user made (AI picture) has no prepared props: the same stage and turn, person only.
    const layout = layouts[outfit.portrait] as Layout | undefined
    const [poseImage, decorImage] = await Promise.all([loadImage(art.pose, signal), layout ? loadImage(art.decor, signal) : Promise.resolve(undefined)])
    if (signal.aborted || this.closed) throw aborted()
    const pose = this.texture(poseImage)
    if (!layout || !decorImage) { try { this.renderer.initTexture(pose); return { pose } } catch (error) { pose.dispose(); throw error } }
    const decor = this.texture(decorImage)
    const crops = layout.props.map(crop => {
      const texture = decor.clone(); texture.offset.set(crop.x, 1 - crop.y - crop.height); texture.repeat.set(crop.width, crop.height); texture.needsUpdate = true
      return texture
    })
    const textures = { pose, upper: crops[0], lower: crops[1], layout }
    try {
      // Upload before selection starts; front-face exchange never waits for texture decoding.
      for (const texture of [pose, ...crops]) this.renderer.initTexture(texture)
      return textures
    } catch (error) { this.releaseOutfit(textures); throw error }
    finally { decor.dispose() }
  }
  private releaseOutfit(textures: OutfitTextures) { textures.pose.dispose(); textures.upper?.dispose(); textures.lower?.dispose() }
  show(id: string) {
    if (id === this.id) return
    const textures = this.cache.peek(id)
    if (!textures) throw new Error('装扮纹理尚未准备好')
    const attach = (mesh: ReturnType<WardrobeScene['imagePlane']>, texture: THREE.Texture) => {
      mesh.material.map = texture; mesh.material.needsUpdate = true; mesh.visible = true
      const depth = mesh.customDepthMaterial as THREE.MeshDepthMaterial; depth.map = texture; depth.needsUpdate = true
    }
    attach(this.person, textures.pose)
    if (textures.upper && textures.lower) { attach(this.upper, textures.upper); attach(this.lower, textures.lower) } else { this.upper.visible = false; this.lower.visible = false }
    // Replacement portraits can have a different canvas ratio. Keep their proportions
    // while retaining the shared height, planted feet and constant stage envelope.
    const image = textures.pose.image as HTMLImageElement
    this.personWidth = 441 * image.naturalWidth / image.naturalHeight
    this.person.scale.set(this.personWidth, 441, 1)
    const size = (crop: Crop, maxW: number, maxH: number) => { const w = Math.min(maxW, maxH * crop.aspect); return [w, w / crop.aspect] }
    if (textures.layout) {
      const [uw, uh] = size(textures.layout.props[0], 85, 102), [lw, lh] = size(textures.layout.props[1], 65, 86)
      this.upper.scale.set(uw, uh, 1); this.lower.scale.set(lw, lh, 1)
      this.upperX = Math.min(170, Math.max(132, (textures.layout.upperRight - .5) * this.personWidth + uw / 2 + 9))
      this.lowerX = Math.max(-170, Math.min(-127, (textures.layout.lowerLeft - .5) * this.personWidth - lw / 2 - 9))
    }
    this.id = id
    this.host.dataset.wardrobePalette = wardrobeStyle(characterOutfits.find(o => o.id === id)!).palette
    this.updateTheme()
  }
  resize() {
    const { width, height } = this.host.getBoundingClientRect()
    this.width = Math.max(1, width); this.height = Math.max(1, height)
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 1.5))
    this.renderer.setSize(this.width, this.height, false)
    this.camera.aspect = this.width / this.height; this.camera.fov = 2 * Math.atan(this.height / 2200) * 180 / Math.PI; this.camera.updateProjectionMatrix()
    // Constant envelope for all 60 outfits: no per-selection change in scale or panel geometry.
    this.reserved = parseFloat(getComputedStyle(this.host).getPropertyValue('--wardrobe-reserved')) || 0
  }
  render(frame: ReturnType<WardrobeMotion['frame']>) {
    if (this.closed) return
    const started = performance.now(), f = frame
    this.scale = Math.min(this.height / 470, Math.max(1, this.width - this.reserved * f.drawer) / 430, 1.5)
    this.anchor.scale.setScalar(this.scale); this.anchor.position.x = -this.reserved * f.drawer / 2
    this.floor.position.set(this.anchor.position.x, -213 * this.scale, 0)
    this.rig.position.z = f.camera.z * this.scale
    this.rig.rotation.set(-radians(f.camera.rx), radians(f.camera.ry), 0)
    this.world.position.set(f.world.x, -f.world.y, f.world.z)
    this.world.rotation.set(0, radians(f.world.ry), -radians(f.world.rz), 'ZYX')
    this.person.position.set(0, 0, 48); this.person.rotation.y = radians(f.person.ry)
    const position = this.person.geometry.attributes.position
    for (let i = 0; i < position.count; i++) {
      const x = this.personBase[i * 3], y = this.personBase[i * 3 + 1], torso = Math.max(0, Math.min(1, (y * 441 + 170) / 280))
      position.setXY(i, x + f.person.sway * torso / this.personWidth, y + f.person.breath * torso / 441)
    }
    position.needsUpdate = true
    this.upper.position.set(this.upperX + f.upper.x, 58 - f.upper.y, 28)
    this.upper.rotation.set(0, radians(f.upper.ry), -radians(f.upper.rz), 'YZX')
    this.lower.position.set(this.lowerX + f.lower.x, -120 - f.lower.y, 21)
    this.lower.rotation.set(0, radians(f.lower.ry), -radians(f.lower.rz), 'YZX')
    this.renderer.render(this.scene, this.camera); this.frames++; this.lastRenderMs = performance.now() - started
  }
  updateTheme() {
    const style = getComputedStyle(this.host), color = (name: string) => style.getPropertyValue(name).trim()
    const look = wardrobeStyle(characterOutfits.find(o => o.id === this.id) || characterOutfits[0])
    paintWardrobePattern(this.patternCanvas.getContext('2d')!, look, color('--wardrobe-paper'), color('--wardrobe-ink'))
    this.pattern.needsUpdate = true; this.front.color.setRGB(.82, .82, .82)
    this.front.roughness = look.pattern === 'circuit' ? .36 : look.pattern === 'silk' ? .5 : .84
    this.front.metalness = look.pattern === 'circuit' ? .32 : .06
    this.back.color.set(color('--wardrobe-paper')); this.edge.color.set(color('--wardrobe-edge'))
    this.pink.color.set(color('--pink')); this.blue.color.set(color('--blue'))
    if (!this.logo) return
    const canvas = document.createElement('canvas'); canvas.width = 768; canvas.height = 1024
    const ctx = canvas.getContext('2d')!
    ctx.drawImage(this.logo, 236, 253, 296, 296)
    ctx.textAlign = 'center'; ctx.fillStyle = color('--text'); ctx.font = '600 69px "Segoe UI", sans-serif'; ctx.fillText('TooDesktop', 384, 665)
    ctx.fillStyle = color('--text-secondary'); ctx.font = '37px "Microsoft YaHei", sans-serif'; ctx.fillText('图零零', 384, 735)
    this.branding?.dispose(); this.branding = new THREE.CanvasTexture(canvas); this.branding.colorSpace = THREE.SRGBColorSpace
    this.branding.anisotropy = 4; this.logoMesh.material.map = this.branding; this.logoMesh.material.needsUpdate = true
  }
  private buildEnvironment() {
    const scene = new THREE.Scene(); scene.background = new THREE.Color(.55, .55, .55)
    for (const [x, y, z, w, h] of [[-15, 10, 12, 12, 22], [18, 4, -15, 7, 30], [0, 23, 0, 35, 18]]) {
      const panel = new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial({ color: new THREE.Color(4, 4, 4), side: THREE.DoubleSide }))
      panel.position.set(x, y, z); panel.lookAt(0, 0, 0); scene.add(panel)
    }
    const generator = new THREE.PMREMGenerator(this.renderer)
    try { this.environment = generator.fromScene(scene, .02); this.scene.environment = this.environment.texture }
    finally {
      generator.dispose(); scene.traverse(node => { if (node instanceof THREE.Mesh) { node.geometry.dispose(); (node.material as THREE.Material).dispose() } })
    }
  }
  dispose() {
    if (this.closed) return
    this.closed = true; this.abort.abort(); this.cache.dispose(); this.branding?.dispose(); this.pattern.dispose(); this.environment?.dispose()
    const materials = new Set<THREE.Material>()
    this.scene.traverse(node => {
      if (node instanceof THREE.Mesh) { node.geometry.dispose(); (Array.isArray(node.material) ? node.material : [node.material]).forEach(m => materials.add(m)); node.customDepthMaterial?.dispose() }
      if (node instanceof THREE.DirectionalLight) node.shadow.dispose()
    })
    for (const material of materials) material.dispose()
    this.renderer.dispose(); this.canvas.remove()
    if (!this.renderer.getContext().isContextLost()) this.renderer.forceContextLoss()
  }
}
