"""Run with the installed ComfyUI Python; no model inference or CUDA tensors."""
import importlib.util
from pathlib import Path
import unittest
import sys

import torch

root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root / '.data/app/generation/engines/comfyui-0.34.0-win-cu130/ComfyUI'))
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("too_reference", root / "resources/generation-packages/minimax-h3-native/nodes/too_desktop_reference/__init__.py")
module = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = module
spec.loader.exec_module(module)


class ReferenceTimingTest(unittest.TestCase):
    def test_sampler_mlp_reuses_cast_weights_and_preserves_gating(self):
        import comfy.ops
        from comfy.ldm.minimax.model import MLP
        from too_reference.memory import streamed_mlp
        from unittest.mock import patch
        torch.manual_seed(87)
        mlp = MLP(32, 64, dtype=torch.float32, device='cpu', operations=comfy.ops.manual_cast)
        with torch.inference_mode():
            for parameter in mlp.parameters():
                parameter.requires_grad_(False)
                parameter.copy_(torch.randn_like(parameter) * 0.1)
            x = torch.randn(19, 32)
            expected = mlp(x)
            with patch.object(comfy.ops, 'CastBiasWeightContext', wraps=comfy.ops.CastBiasWeightContext) as cast:
                actual = streamed_mlp(mlp, mlp.forward, 0, chunk_size=8)(x)
                self.assertEqual(cast.call_count, 2)
            torch.testing.assert_close(actual, expected, rtol=2e-5, atol=2e-5)

    def test_streamed_attention_keeps_global_keys_values_and_rope(self):
        import comfy.ops
        from comfy.ldm.minimax.model import Attention, rope_rotation_table
        from too_reference.memory import streamed_attention
        torch.manual_seed(27)
        attention = Attention(32, 2, 16, 1e-6, dtype=torch.float32, device='cpu', operations=comfy.ops.manual_cast)
        with torch.inference_mode():
            for name, parameter in attention.named_parameters():
                parameter.requires_grad_(False)
                parameter.copy_(torch.ones_like(parameter) if 'norm' in name else torch.randn_like(parameter) * 0.1)
            x = torch.randn(19, 32)
            for rope in (None, rope_rotation_table(torch.randn(19, 8), torch.float32)):
                with self.subTest(rope=rope is not None):
                    before = x.clone()
                    expected = attention(x, rope_freqs=rope)
                    actual = streamed_attention(attention, attention.forward, chunk_size=8)(x, rope_freqs=rope)
                    torch.testing.assert_close(actual, expected, rtol=2e-5, atol=2e-5)
                    torch.testing.assert_close(x, before)

    def test_dit_temporary_reuse_preserves_segmented_residuals(self):
        import comfy.ops
        from comfy.ldm.minimax.model import DiTBlock, rope_rotation_table
        from too_reference.memory import streamed_attention, streamed_mlp
        torch.manual_seed(71)
        block = DiTBlock(32, 2, 16, 48, 16, 1e-6, 1e-6, dtype=torch.float32, device='cpu', operations=comfy.ops.manual_cast)
        block.requires_grad_(False)
        with torch.inference_mode():
            for name, parameter in block.named_parameters():
                parameter.copy_(torch.ones_like(parameter) if 'norm' in name else torch.randn_like(parameter) * 0.1)
            x = torch.randn(19, 32)
            t = torch.randn(3, 16)
            segments = [(0, 7, 0), (7, 19, torch.arange(12) % 3)]
            rope = rope_rotation_table(torch.randn(19, 8), torch.float32)
            expected = block(x.clone(), t, segments, rope)
            block.attn.forward = streamed_attention(block.attn, block.attn.forward, chunk_size=8, reuse_input=True)
            block.mlp.forward = streamed_mlp(block.mlp, block.mlp.forward, 0, chunk_size=8, reuse_input=True)
            actual = block(x.clone(), t, segments, rope)
            torch.testing.assert_close(actual, expected, rtol=2e-5, atol=2e-5)

    def test_encoder_patch_is_scoped_to_clone_and_restored_on_unpatch(self):
        from comfy.model_patcher import ModelPatcher
        from types import SimpleNamespace

        class Transformer(torch.nn.Module):
            dtype = torch.float32
            def __init__(self):
                super().__init__()
                self.model = torch.nn.Module()
                self.model.layers = torch.nn.ModuleList([torch.nn.Module()])
                self.model.layers[0].mlp = torch.nn.Sequential(torch.nn.Linear(12, 24), torch.nn.SiLU(), torch.nn.Linear(24, 12))
            def forward(self, input_ids, embeds=None, **kwargs):
                return self.model.layers[0].mlp(embeds)

        model = torch.nn.Module()
        model.qwen3vl_32b = torch.nn.Module()
        transformer = model.qwen3vl_32b.transformer = Transformer()
        patcher = ModelPatcher(model, torch.device('cpu'), torch.device('cpu'))
        clip = SimpleNamespace(clone=lambda: SimpleNamespace(patcher=patcher.clone()))
        original = transformer.forward
        original_mlp = transformer.model.layers[0].mlp.forward
        patched = module.TooDesktopH3BoundedEncoder().prepare(clip)[0].patcher
        self.assertEqual(patcher.object_patches, {})
        self.assertEqual(transformer.forward, original)
        with torch.inference_mode():
            x = torch.randn(1, 1031, 12)
            expected = transformer(None, embeds=x)
            patched.patch_model(load_weights=False)
            try:
                torch.testing.assert_close(transformer(None, embeds=x), expected)
            finally:
                patched.unpatch_model(unpatch_weights=False)
        self.assertEqual(transformer.forward, original)
        self.assertEqual(transformer.model.layers[0].mlp.forward, original_mlp)

    def test_encoder_uses_model_precision_without_rewriting_reference_metadata(self):
        embeds = torch.randn(1, 9, 12)
        metadata = [{"index": 2, "size": 3, "type": "image"}]
        def forward(input_ids, **kwargs):
            self.assertIsNone(input_ids)
            self.assertEqual(kwargs["embeds"].dtype, torch.float16)
            self.assertEqual(kwargs["dtype"], torch.float16)
            self.assertIs(kwargs["embeds_info"], metadata)
            return kwargs["embeds"].float()
        output = module.encoder_compute_precision(forward, torch.float16)(None, embeds=embeds, embeds_info=metadata, dtype=torch.float32)
        torch.testing.assert_close(output, embeds, rtol=1e-3, atol=1e-3)
        self.assertEqual(embeds.dtype, torch.float32)

    def test_bounded_mlp_preserves_tokens_dtype_and_input(self):
        torch.manual_seed(123)
        network = torch.nn.Sequential(torch.nn.Linear(12, 32), torch.nn.SiLU(), torch.nn.Linear(32, 12))
        seen = []
        def forward(x):
            seen.append(x.shape[-2])
            return network(x)
        for count in (3, 9, 33):
            with self.subTest(tokens=count), torch.inference_mode():
                x = torch.randn(2, count, 12)
                original = x.clone()
                expected = network(x)
                actual = module.bounded_mlp(forward, 0, chunk_size=8)(x)
                torch.testing.assert_close(actual, expected)
                torch.testing.assert_close(x, original)
                self.assertEqual(actual.dtype, x.dtype)
                self.assertLessEqual(max(seen), 8)
                seen.clear()

    def test_source_clock_and_audio_duration(self):
        for fps in (24, 30, 60, 12, 29.97):
            with self.subTest(fps=fps):
                source = torch.arange(int(fps * 10), dtype=torch.float32).reshape(-1, 1, 1, 1)
                waveform = torch.ones(1, 2, 320000)
                frames, audio = module.TooDesktopReferenceVideo().prepare(source, fps, 107, {"waveform": waveform, "sample_rate": 32000})
                self.assertEqual(len(frames), 107)
                self.assertAlmostEqual(frames[-1].item() / fps, 106 / 24, delta=1 / fps)
                self.assertEqual(audio["waveform"].shape[-1], round(107 / 24 * 32000))
                self.assertEqual(waveform.shape[-1], 320000)

    def test_short_silent_video_and_invalid_input(self):
        source = torch.zeros(60, 1, 1, 3)
        frames, audio = module.TooDesktopReferenceVideo().prepare(source, 30, 362)
        self.assertEqual(len(frames), 39)  # 2 seconds, aligned down to 17n+5.
        self.assertIsNone(audio)
        for fps in (0, float('nan'), float('inf')):
            with self.assertRaises(ValueError):
                module.TooDesktopReferenceVideo().prepare(source, fps, 107)
        with self.assertRaises(ValueError):
            module.TooDesktopReferenceVideo().prepare(source[:1], 60, 107)


if __name__ == '__main__':
    unittest.main()
