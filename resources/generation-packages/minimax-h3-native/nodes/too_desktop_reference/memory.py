"""Bounded dense H3 execution. No reference tokens or attention connections are removed."""
import torch
import logging


def streamed_mlp(mlp, original, index, chunk_size=4096, reuse_input=False):
    def run(x):
        count = x.shape[-2]
        if count <= chunk_size:
            return original(x)
        import comfy.ops
        import comfy.quant_ops as quant
        import comfy.model_management as mm
        logging.info("TooDesktop H3 sampler MLP %d: tokens=%d chunk=%d shared_weights=True", index, count, chunk_size)
        result = x if reuse_input else torch.empty_like(x)
        with comfy.ops.CastBiasWeightContext(mlp.fc1, x[:1], offloadable=True,
                compute_dtype=x.dtype, want_requant=True) as (up_weight, up_bias):
            with comfy.ops.CastBiasWeightContext(mlp.fc2, x[:1], offloadable=True,
                    compute_dtype=x.dtype, want_requant=True) as (down_weight, down_bias):
                fused = isinstance(down_weight, quant.QuantizedTensor) and down_weight._layout_cls == "TensorWiseINT8Layout" and not getattr(down_weight._params, "transposed", False)
                if fused:
                    data, scale = quant.TensorWiseINT8Layout.get_plain_tensors(down_weight)
                for start in range(0, count, chunk_size):
                    mm.throw_exception_if_processing_interrupted()
                    end = min(start + chunk_size, count)
                    h = torch.nn.functional.linear(x[start:end], up_weight, up_bias)
                    if fused:
                        output = quant.ck.int8_linear(h, data, scale, down_bias, x.dtype,
                            convrot=getattr(down_weight._params, "convrot", False),
                            convrot_groupsize=getattr(down_weight._params, "convrot_groupsize", 256), input_act="swiglu")
                    else:
                        gate, up = h.chunk(2, dim=-1)
                        output = torch.nn.functional.linear(torch.nn.functional.silu(gate) * up, down_weight, down_bias)
                    result[start:end] = output
                    del h, output
        return result
    return run


def streamed_attention(attention, original, chunk_size=4096, reuse_input=False, index=0):
    def run(x, rope_freqs=None, transformer_options=None):
        options = transformer_options or {}
        count = x.shape[0]
        if count <= chunk_size or options.get("optimized_attention_override"):
            return original(x, rope_freqs=rope_freqs, transformer_options=options)
        import comfy.ops
        import comfy.quant_ops
        import comfy.model_management as mm
        from comfy.ldm.modules.attention import optimized_attention

        heads, dim = attention.heads, attention.head_dim
        inner = heads * dim
        # Keep global K/V, but recompute only the current Q slab. This avoids a
        # full Q tensor, the stock full V clone and a second full attention output.
        keys = torch.empty((count, heads, dim), device=x.device, dtype=x.dtype)
        values = torch.empty_like(keys)
        # DiTBlock passes a fresh normalized temporary. Once global K/V exist,
        # each Q slab consumes only its own input rows, so that slab can hold its
        # output. The residual stream is separate and is never overwritten here.
        result = x if reuse_input else torch.empty_like(x)
        if x.is_cuda:
            logging.info("TooDesktop H3 attention %d: tokens=%d allocated_mb=%.1f reserved_mb=%.1f reuse_input=%s",
                index, count, torch.cuda.memory_allocated() / 2**20, torch.cuda.memory_reserved() / 2**20, reuse_input)
        q_weight = mm.cast_to(attention.q_norm.weight, device=x.device)
        k_weight = mm.cast_to(attention.k_norm.weight, device=x.device)

        def project(start, end, weight, bias):
            q, k, v = torch.nn.functional.linear(x[start:end], weight, bias).split(inner, dim=-1)
            q = q.view(1, end - start, heads, dim)
            k = k.view(1, end - start, heads, dim)
            if rope_freqs is not None:
                comfy.quant_ops.ck.rms_rope_split_half_(q, k, rope_freqs[:, start:end], q_weight, k_weight,
                    epsilon=attention.q_norm.eps, rot_dim=rope_freqs.shape[-3] * 2)
            else:
                q = attention.q_norm(q)
                k = attention.k_norm(k)
            return q[0], k[0], v.view(end - start, heads, dim)

        # H3's pinned INT8 ConvRot matrices use weight-only quantization. Retain
        # the native quantized weight for both passes instead of re-uploading it
        # for every slab. This is scoped to one attention invocation.
        with comfy.ops.CastBiasWeightContext(attention.qkv_proj, x[:1], offloadable=True,
                compute_dtype=x.dtype, want_requant=True) as (weight, bias):
            for start in range(0, count, chunk_size):
                mm.throw_exception_if_processing_interrupted()
                end = min(start + chunk_size, count)
                q, k, v = project(start, end, weight, bias)
                keys[start:end].copy_(k)
                values[start:end].copy_(v)
                del q, k, v
            key_heads = keys.transpose(0, 1).unsqueeze(0)
            value_heads = values.transpose(0, 1).unsqueeze(0)
            with comfy.ops.CastBiasWeightContext(attention.out_proj, x[:1], offloadable=True,
                    compute_dtype=x.dtype, want_requant=True) as (out_weight, out_bias):
                for start in range(0, count, chunk_size):
                    mm.throw_exception_if_processing_interrupted()
                    end = min(start + chunk_size, count)
                    q, k, v = project(start, end, weight, bias)
                    del k, v
                    output = optimized_attention(q.transpose(0, 1).unsqueeze(0), key_heads, value_heads,
                        heads, mask=None, skip_reshape=True, transformer_options=options)
                    result[start:end] = torch.nn.functional.linear(output.squeeze(0), out_weight, out_bias)
                    del q, output
        return result
    return run


class TooDesktopH3BoundedModel:
    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"model": ("MODEL",)}}

    RETURN_TYPES = ("MODEL",)
    FUNCTION = "prepare"
    CATEGORY = "TooDesktop/reference"

    def prepare(self, model):
        patched = model.clone()
        blocks = patched.get_model_object("diffusion_model.blocks")
        for index, block in enumerate(blocks):
            for projection in (block.attn.qkv_proj, block.attn.out_proj, block.mlp.fc1, block.mlp.fc2):
                if getattr(projection, "quant_format", None) != "int8_tensorwise":
                    raise ValueError("H3 显存适配需要内置 INT8 模型，请重新选择内置生成包")
            path = f"diffusion_model.blocks.{index}"
            patched.add_object_patch(path + ".attn.forward", streamed_attention(block.attn,
                patched.get_model_object(path + ".attn.forward"), reuse_input=True, index=index))
            patched.add_object_patch(path + ".mlp.forward", streamed_mlp(block.mlp,
                patched.get_model_object(path + ".mlp.forward"), index, reuse_input=True))
        return (patched,)
