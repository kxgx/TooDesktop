import type { GenerationBackend, GenerationInput, GenerationProgress } from './backend.ts'
import { InferenceResources } from '../ai/resources.ts'
export class ScheduledGenerationBackend implements GenerationBackend {
  constructor(private backend: GenerationBackend, private resources: InferenceResources) { resources.register('h3', () => backend.close()) }
  status() { return this.backend.status() }
  activate(id: string) { return this.backend.activate(id) }
  run(id: string,input: GenerationInput,progress:(value:GenerationProgress)=>void,signal:AbortSignal) { return this.resources.run('h3',signal,()=>this.backend.run(id,input,progress,signal)) }
  close() { return this.backend.close() }
}
