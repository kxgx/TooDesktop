"""Opt-in CUDA parity check using installed H3 weights. Run only with generation idle."""
import importlib.util
from pathlib import Path
import json
import sys

root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root / '.data/app/generation/engines/comfyui-0.34.0-win-cu130/ComfyUI'))
sys.argv = [sys.argv[0], '--disable-dynamic-vram', '--disable-async-offload', '--disable-pinned-memory']
import comfy.options
comfy.options.enable_args_parsing()
import torch
import comfy.sd
from comfy.ldm.minimax.model import rope_rotation_table

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location('too_reference', root / 'resources/generation-packages/minimax-h3-native/nodes/too_desktop_reference/__init__.py')
module = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = module
spec.loader.exec_module(module)
from too_reference.memory import streamed_attention, streamed_mlp

with torch.inference_mode():
    model = comfy.sd.load_diffusion_model(str(root / '.data/app/generation/models/diffusion_models/minimax_h3_ref2va_pruned_int8_convrot.safetensors'))
    block = model.model.diffusion_model.blocks[0]
    torch.manual_seed(77)
    x = torch.randn(257, model.model.diffusion_model.hidden_size, dtype=torch.bfloat16, device='cuda')
    rope = rope_rotation_table(torch.randn(257, 96, dtype=torch.float32, device='cuda'), torch.bfloat16)
    expected = block.attn(x, rope_freqs=rope)
    attention_input = x.clone()
    actual = streamed_attention(block.attn, block.attn.forward, chunk_size=64, reuse_input=True)(attention_input, rope_freqs=rope)
    assert actual.data_ptr() == attention_input.data_ptr()
    reference_mlp = block.mlp(x)
    mlp_input = x.clone()
    bounded_mlp = streamed_mlp(block.mlp, block.mlp.forward, 0, chunk_size=64, reuse_input=True)(mlp_input)
    assert bounded_mlp.data_ptr() == mlp_input.data_ptr()
    torch.cuda.synchronize()
    result = {}
    for name, left, right in [('attention', expected, actual), ('mlp', reference_mlp, bounded_mlp)]:
        assert torch.isfinite(right).all()
        error = (left.float() - right.float()).norm() / left.float().norm().clamp_min(1e-8)
        cosine = torch.nn.functional.cosine_similarity(left.float().flatten(), right.float().flatten(), dim=0)
        result[name] = {'relativeL2': error.item(), 'cosine': cosine.item(), 'maxAbs': (left.float() - right.float()).abs().max().item()}
        assert error < 0.01 and cosine > 0.999, (name, result[name])
    print(json.dumps(result))
