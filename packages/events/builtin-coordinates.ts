import { isDeepStrictEqual } from 'node:util'
import { actionSchema, type DesktopAction, type EventDraft } from '../contracts/index.ts'

// Approved V1 packs were authored on the right half of a two-screen desktop.
// Match the original action payload, never guess the origin of arbitrary user work.
const originals: { id: string; sourceId: string; actions: unknown[] }[] = [
  {
    "id": "8f7330c1-6669-45c4-b5bf-4fa35ac0d3c3",
    "actions": [
      {
        "id": "5f33f4f0-3572-4613-bcc2-e1d0cbbc16a9",
        "atMs": 4734,
        "trackId": "794b23a7-d75c-4340-a0d4-2ecb0a427109",
        "kind": "force-field",
        "durationMs": 1000,
        "region": {
          "x": 0.5,
          "y": 0,
          "width": 0.5,
          "height": 1
        },
        "shape": "rectangle",
        "forceType": "repel",
        "strength": 4,
        "angleDeg": 0,
        "center": {
          "x": 0.5,
          "y": 0.5
        },
        "feather": 0.2,
        "damping": 4
      },
      {
        "id": "46a0c650-bf27-46d3-b0a0-2e105d39137b",
        "atMs": 6313,
        "trackId": "697e49d2-652d-4cc0-b0f6-f6f0755aa2b4",
        "kind": "force-field",
        "durationMs": 649,
        "region": {
          "x": 0.5,
          "y": 0,
          "width": 0.5,
          "height": 1
        },
        "shape": "rectangle",
        "forceType": "directional",
        "strength": 2,
        "angleDeg": 180,
        "center": {
          "x": 0.5,
          "y": 0.5
        },
        "feather": 0.2,
        "damping": 4
      },
      {
        "id": "466fac90-694d-4f8f-bf22-26300094f7cd",
        "atMs": 6604,
        "trackId": "2714edcc-c49f-48c0-bd4c-ffac1cd78d5f",
        "kind": "force-field",
        "durationMs": 663,
        "region": {
          "x": 0.5,
          "y": 0,
          "width": 0.5,
          "height": 1
        },
        "shape": "rectangle",
        "forceType": "directional",
        "strength": 2,
        "angleDeg": 0,
        "center": {
          "x": 0.5,
          "y": 0.5
        },
        "feather": 0.2,
        "damping": 4
      },
      {
        "id": "65d23e87-9ce8-4ad0-bfba-143dfb86c27f",
        "atMs": 6962,
        "trackId": "3664ffd7-be09-435d-8fb6-29d30e076bf7",
        "kind": "force-field",
        "durationMs": 658,
        "region": {
          "x": 0.5,
          "y": 0,
          "width": 0.5,
          "height": 1
        },
        "shape": "rectangle",
        "forceType": "directional",
        "strength": 2,
        "angleDeg": 180,
        "center": {
          "x": 0.5,
          "y": 0.5
        },
        "feather": 0.2,
        "damping": 4
      }
    ],
    "sourceId": "637d5728-3d4b-4e90-ac06-323d32bff1df"
  },
  {
    "id": "50cae988-7b70-441d-9484-e08df837dd59",
    "actions": [
      {
        "id": "d0672f3a-e5b4-4ba1-aa27-4cdd10f9e413",
        "atMs": 3858,
        "trackId": "3959d0a0-b7af-4097-8836-b11b718148d6",
        "kind": "icons-fall",
        "region": {
          "x": 0.5,
          "y": 0,
          "width": 0.12886503316198294,
          "height": 0.36464821304467737
        },
        "durationMs": 900,
        "staggerMs": 0,
        "order": "center-out",
        "style": "tumble",
        "direction": "down",
        "strength": 1,
        "seed": 42,
        "settleAtBottom": true,
        "motion": {
          "preset": "explode",
          "emitter": "radial",
          "speed": 0.65,
          "angleDeg": 0,
          "spreadDeg": 60,
          "gravity": 1.35,
          "drag": 0.16,
          "spin": 1.4,
          "restitution": 0.46
        }
      },
      {
        "id": "f18df1e6-ac48-4bcd-957c-daf13195c78f",
        "atMs": 4758,
        "trackId": "29bc7c0b-b7d2-49e1-b4ae-651926b78898",
        "kind": "icons-fall",
        "region": {
          "x": 0.861275560672645,
          "y": 0,
          "width": 0.138724439327355,
          "height": 0.4567738428147227
        },
        "durationMs": 900,
        "staggerMs": 0,
        "order": "center-out",
        "style": "tumble",
        "direction": "down",
        "strength": 1,
        "seed": 42,
        "settleAtBottom": true,
        "motion": {
          "preset": "explode",
          "emitter": "radial",
          "speed": 0.65,
          "angleDeg": 0,
          "spreadDeg": 60,
          "gravity": 1.35,
          "drag": 0.16,
          "spin": 1.4,
          "restitution": 0.46
        }
      },
      {
        "id": "64abe2ca-45a4-4ddb-be1e-386e6e02e14b",
        "atMs": 5681,
        "trackId": "033d159e-9968-451f-ac43-b39d2cbc44eb",
        "kind": "icons-fall",
        "region": {
          "x": 0.4891027616066941,
          "y": 0.5542812327576827,
          "width": 0.1475460132647931,
          "height": 0.4457187672423173
        },
        "durationMs": 900,
        "staggerMs": 0,
        "order": "center-out",
        "style": "tumble",
        "direction": "down",
        "strength": 1,
        "seed": 42,
        "settleAtBottom": true,
        "motion": {
          "preset": "explode",
          "emitter": "radial",
          "speed": 0.65,
          "angleDeg": 0,
          "spreadDeg": 60,
          "gravity": 1.35,
          "drag": 0.16,
          "spin": 1.4,
          "restitution": 0.46
        }
      },
      {
        "id": "64dda251-9426-4bcd-a0b3-e067ae6c2313",
        "atMs": 6547,
        "trackId": "2cd79468-08b5-44c3-bdbc-350979eb53f9",
        "kind": "icons-fall",
        "region": {
          "x": 0.5,
          "y": 0,
          "width": 0.5,
          "height": 1
        },
        "durationMs": 3847,
        "staggerMs": 70,
        "order": "top-to-bottom",
        "style": "float",
        "direction": "down",
        "strength": 1,
        "seed": 42,
        "settleAtBottom": true,
        "motion": {
          "preset": "float",
          "emitter": "radial",
          "speed": 0.38,
          "angleDeg": 0,
          "spreadDeg": 60,
          "gravity": 0.08,
          "drag": 0.12,
          "spin": 0.28,
          "restitution": 0.12
        }
      }
    ],
    "sourceId": "403dfe5f-bd2f-45f5-b226-2094e6bfd839"
  },
  {
    "id": "39550603-81b5-4566-8dc7-18a7b77bda54",
    "actions": [],
    "sourceId": "7a1e665e-5e69-4ebf-bd0e-497c200c9b76"
  }
]
function signature(action: DesktopAction) { const { id, trackId, ...rest } = action; return rest }
export function repairBuiltinCoordinates(spec: EventDraft): EventDraft {
  const original = originals.find(e => e.id === spec.id || e.sourceId === spec.id)
  if (!original) return spec
  const actions = spec.actions.map(action => {
    if ((action.kind !== 'icons-fall' && action.kind !== 'force-field') || action.coordinateSpace) return action
    if (!original.actions.some(a => isDeepStrictEqual(signature(actionSchema.parse(a)), signature(action)))) return action
    const r = action.region, left = Math.max(0, (r.x - .5) * 2), right = Math.min(1, (r.x + r.width - .5) * 2)
    return { ...action, coordinateSpace: 'primary' as const, region: { ...r, x: left, width: right - left } }
  })
  return actions.some((a, i) => a !== spec.actions[i]) ? { ...spec, actions } : spec
}
