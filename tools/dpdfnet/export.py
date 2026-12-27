"""Writes the weights of DPDFNet for crates/dpdfnet, and what the official runtime makes of a test
signal, from https://huggingface.co/Ceva-IP/DPDFNet/blob/main/onnx/dpdfnet2_48khz_hr.onnx:

    python tools/dpdfnet/export.py dpdfnet2_48khz_hr.onnx crates/dpdfnet

Needs the packages numpy, onnx and onnxruntime. Weights are half floats in the order in which
Weights::read takes them, matrices as [outputs][inputs].
"""

import sys
from pathlib import Path

import numpy as np
import onnx
import onnxruntime
from onnx import numpy_helper

BINS = 481
REFERENCE_FRAMES = 40

source, crate = sys.argv[1], Path(sys.argv[2])
model = onnx.load(source)
metadata = {entry.key: entry.value for entry in model.metadata_props}
tensors = {t.name: numpy_helper.to_array(t) for t in model.graph.initializer}
for node in model.graph.node:
    if node.op_type == "Constant":
        tensors[node.output[0]] = numpy_helper.to_array(node.attribute[0].t)
written = []


def put(values):
    written.append(np.asarray(values, dtype=np.float32).ravel())


def named(name):
    return tensors["model." + name]


def inputs_of(path, operation):
    """The weights of the only `operation` below `path`: PyTorch's exporter renamed them."""
    [node] = [
        n for n in model.graph.node if n.op_type == operation and n.name.startswith("/model/" + path + "/")
    ]
    return [tensors[name] for name in node.input[1:] if name in tensors]


def pointwise(path):
    weight, bias = inputs_of(path, "Conv")
    put(weight[:, :, 0, 0])
    put(bias)


def depthwise(name):
    put(named(name)[:, 0, 0, :].T)


def scale(path):
    weight, bias = inputs_of(path, "Conv")
    put(weight)
    put(bias)


def grouped(name):
    put(named(name + ".weight").transpose(0, 2, 1))
    put(named(name + ".bias"))


def gru(name):
    for part in ("weight_ih", "bias_ih", "weight_hh", "bias_hh"):
        put(named(f"{name}.grucell.{part}"))


def dual_path(name):
    path = name.replace(".", "/")
    for block in range(2):
        weight, recurrent, bias = inputs_of(f"{path}/blocks.{block}/intra_gru", "GRU")[:3]
        # ONNX has update, reset, candidate where the other cells have reset, update, candidate.
        reset_first = np.r_[64:128, 0:64, 128:192]
        for direction in range(2):
            put(weight[direction][reset_first])
            put(bias[direction][:192][reset_first])
            put(recurrent[direction][reset_first])
            put(bias[direction][192:][reset_first])
        put(inputs_of(f"{path}/blocks.{block}/fc_intra", "MatMul")[0].T)
        for part in ("fc_intra.bias", "ln_intra.weight", "ln_intra.bias"):
            put(named(f"{name}.blocks.{block}.{part}"))
        gru(f"{name}.blocks.{block}.inter_gru")
        for part in ("fc_inter.weight", "fc_inter.bias", "ln_inter.weight", "ln_inter.bias"):
            put(named(f"{name}.blocks.{block}.{part}"))


put(metadata["erb_norm_init"].split(","))
put(metadata["spec_norm_init"].split(","))
put(np.broadcast_to(tensors["/model/erb_norm/Constant_8_output_0"], (1, 1, BINS)))

weight, bias = inputs_of("enc/erb_conv0", "Conv")
put(weight.reshape(64, 9))
put(bias)
for stage in (1, 2, 3):
    depthwise(f"enc.erb_conv{stage}.0.weight")
    pointwise(f"enc/erb_conv{stage}/erb_conv{stage}.1")
dual_path("enc.dprnn_erb")

both = np.zeros((64, 18), np.float32)
both[:32, :9] = named("enc.df_conv0.1.convs.0.weight").reshape(32, 9)
both[32:, 9:] = named("enc.df_conv0.1.convs.1.weight").reshape(32, 9)
put(both)
pointwise("enc/df_conv0/df_conv0.2")
depthwise("enc.df_conv1.0.weight")
pointwise("enc/df_conv1/df_conv1.1")
dual_path("enc.dprnn_df")
grouped("enc.df_fc_emb.0")
grouped("enc.erb_fc_emb.0")
grouped("enc.emb_gru.linear_in.0")
gru("enc.emb_gru.gru.0")
grouped("enc.emb_gru.linear_out.0")

grouped("erb_dec.emb_gru.linear_in.0")
gru("erb_dec.emb_gru.gru.0")
gru("erb_dec.emb_gru.gru.1")
grouped("erb_dec.emb_gru.linear_out.0")
grouped("erb_dec.erb_fc_emb.0")
for stage, copies in ((3, 2), (2, 2), (1, 3)):
    scale(f"erb_dec/conv{stage}p")
    for copy in range(copies):
        depthwise(f"erb_dec.convt{stage}.0.convs.{copy}.weight")
    pointwise(f"erb_dec/convt{stage}/convt{stage}.1")
scale("erb_dec/conv0p")
weight, bias = inputs_of("erb_dec/conv0_out", "Conv")
put(weight[0, :, 0, :].T)
put(bias)

grouped("df_dec.df_gru.linear_in.0")
gru("df_dec.df_gru.gru.0")
gru("df_dec.df_gru.gru.1")
grouped("df_dec.df_skip")
grouped("df_dec.df_out.0")
# The two halves and the 1x1 convolution after them are linear, so one matrix does it all.
halves = np.zeros((10, 64, 5), np.float32)
halves[:5, :32] = named("df_dec.df_convp.1.convs.0.weight")[..., 0]
halves[5:, 32:] = named("df_dec.df_convp.1.convs.1.weight")[..., 0]
weight, bias = inputs_of("df_dec/df_convp/df_convp.2", "Conv")
put(np.einsum("oh,hit->toi", weight[:, :, 0, 0], halves))
put(bias)

weights = np.concatenate(written)
weights.astype("<f2").tofile(crate / "src/weights.f16")
print(len(weights), "weights")

session = onnxruntime.InferenceSession(source, providers=["CPUExecutionProvider"])
state = np.zeros(int(metadata["state_size"]), np.float32)
start = np.concatenate([np.array(metadata[k].split(","), np.float32) for k in ("erb_norm_init", "spec_norm_init")])
state[: len(start)] = start
# The same signal as in the tests of crates/dpdfnet.
time = np.arange((REFERENCE_FRAMES + 1) * 480)
noise = (time * 7919 % 1009) / 1009 - 0.5
tone = np.sin(2 * np.pi * 180 / 48000 * (time % 48000)) * (time % 4800 < 2400)
sound = (0.05 * noise + 0.2 * tone).astype(np.float32)
window = np.sin(np.pi / 2 * np.sin(np.pi * (np.arange(960) + 0.5) / 960) ** 2)
for frame in range(REFERENCE_FRAMES):
    spectrum = np.fft.rfft(sound[frame * 480 :][:960] * window)
    parts = np.stack([spectrum.real, spectrum.imag], -1).astype(np.float32)[None, None]
    result, state = session.run(None, {"spec": parts, "state_in": state})
result.astype("<f4").tofile(crate / "src/reference.f32")
