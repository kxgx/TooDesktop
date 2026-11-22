"""TooDesktop-owned adapter; loaded through ComfyUI's public custom-node path."""
import logging
import math

import torch


def encoder_compute_precision(forward, dtype):
    def run(*args, **kwargs):
        embeds = kwargs.get("embeds")
        if embeds is not None:
            logging.info("TooDesktop H3 encoder: tokens=%d input_dtype=%s compute_dtype=%s", embeds.shape[-2], embeds.dtype, dtype)
            kwargs["embeds"] = embeds.to(dtype=dtype)
        kwargs["dtype"] = dtype
        return forward(*args, **kwargs)
    return run


def bounded_mlp(forward, index, chunk_size=1024, stage="encoder"):
    """MLP tokens are independent; preserve dtype and the complete attention context."""
    def run(x):
        if x.shape[-2] <= chunk_size:
            return forward(x)
        logging.info("TooDesktop H3 %s MLP %d: tokens=%d dtype=%s chunk=%d", stage, index, x.shape[-2], x.dtype, chunk_size)
        output = torch.empty_like(x)
        for start in range(0, x.shape[-2], chunk_size):
            # This checkpoint also makes cancellation observable between bounded operations.
            import comfy.model_management
            comfy.model_management.throw_exception_if_processing_interrupted()
            output[..., start:start + chunk_size, :] = forward(x[..., start:start + chunk_size, :])
        return output
    return run


class TooDesktopH3BoundedEncoder:
    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"clip": ("CLIP",)}}

    RETURN_TYPES = ("CLIP",)
    FUNCTION = "prepare"
    CATEGORY = "TooDesktop/reference"

    def prepare(self, clip):
        patched = clip.clone()
        transformer = patched.patcher.get_model_object("qwen3vl_32b.transformer")
        if transformer.dtype not in (torch.float16, torch.bfloat16, torch.float32):
            raise ValueError("H3 编码器计算精度不受支持")
        path = "qwen3vl_32b.transformer.forward"
        patched.patcher.add_object_patch(path, encoder_compute_precision(patched.patcher.get_model_object(path), transformer.dtype))
        prefix = "qwen3vl_32b.transformer.model.layers"
        layers = patched.patcher.get_model_object(prefix)
        for index, _layer in enumerate(layers):
            path = f"{prefix}.{index}.mlp.forward"
            original = patched.patcher.get_model_object(path)
            patched.patcher.add_object_patch(path, bounded_mlp(original, index))
        return (patched,)


class TooDesktopReferenceVideo:
    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {
            "images": ("IMAGE",),
            "fps": ("FLOAT", {"default": 24.0, "min": 0.001, "max": 1000.0}),
            "max_frames": ("INT", {"default": 124, "min": 5, "max": 362}),
        }, "optional": {"audio": ("AUDIO",)}}

    RETURN_TYPES = ("IMAGE", "AUDIO")
    RETURN_NAMES = ("images", "audio")
    FUNCTION = "prepare"
    CATEGORY = "TooDesktop/reference"

    def prepare(self, images, fps, max_frames, audio=None):
        if not math.isfinite(fps) or fps <= 0 or images.shape[0] == 0:
            raise ValueError("参考视频帧率或画面无效，请更换素材")
        # H3 consumes a 24 FPS tensor, not a video carrying its original rate.
        # Sample the source clock before H3's 17n+5 frame alignment/truncation.
        count = min(max_frames, math.floor(images.shape[0] * 24 / fps + 1e-6))
        count -= (count - 5) % 17
        if count < 5:
            raise ValueError("参考视频过短，请使用至少 2 秒的视频")
        indices = (torch.arange(count, device=images.device, dtype=torch.float64) * fps / 24).floor().long()
        frames = images[indices.clamp(max=images.shape[0] - 1)]
        soundtrack = None
        if audio is not None:
            samples = min(audio["waveform"].shape[-1], round(count / 24 * audio["sample_rate"]))
            if samples > 0:
                soundtrack = {**audio, "waveform": audio["waveform"][..., :samples]}
        logging.info("TooDesktop reference video: source_frames=%d source_fps=%.6f target_frames=%d target_fps=24 audio=%s",
                     images.shape[0], fps, count, soundtrack is not None)
        return frames, soundtrack


from .memory import TooDesktopH3BoundedModel

NODE_CLASS_MAPPINGS = {"TooDesktopReferenceVideo": TooDesktopReferenceVideo, "TooDesktopH3BoundedEncoder": TooDesktopH3BoundedEncoder, "TooDesktopH3BoundedModel": TooDesktopH3BoundedModel}
NODE_DISPLAY_NAME_MAPPINGS = {"TooDesktopReferenceVideo": "TooDesktop 参考视频帧率适配", "TooDesktopH3BoundedEncoder": "TooDesktop H3 编码显存管理"}
