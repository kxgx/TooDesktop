class CompanionRecorder extends AudioWorkletProcessor {
 constructor(){super();this.buffer=new Float32Array(2048);this.offset=0;this.frames=0;this.lastVoice=0;this.heard=false;this.done=false}
 process(inputs){if(this.done)return false;const input=inputs[0]?.[0];if(!input)return true;let energy=0;for(const value of input){energy+=value*value;this.buffer[this.offset++]=value;if(this.offset===this.buffer.length){this.port.postMessage({audio:this.buffer.buffer},[this.buffer.buffer]);this.buffer=new Float32Array(2048);this.offset=0}}
  this.frames+=input.length;if(Math.sqrt(energy/input.length)>.012){this.heard=true;this.lastVoice=this.frames}
  if(this.frames>sampleRate*30||this.heard&&this.frames-this.lastVoice>sampleRate*1.1||!this.heard&&this.frames>sampleRate*12){if(this.offset){const tail=this.buffer.slice(0,this.offset);this.port.postMessage({audio:tail.buffer},[tail.buffer])}this.done=true;this.port.postMessage({done:true,heard:this.heard});return false}return true
 }
}
registerProcessor('companion-recorder',CompanionRecorder)
