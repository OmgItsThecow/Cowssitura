#!/usr/bin/env python3
"""
Generate a 100% offline, royalty-free, SoundFont 2.01 (.sf2) studio instrument bank
for Cowssitura:
  - Program 0  (Bank 0): Cowssitura Studio Piano (multi-sampled warm acoustic/electric grand)
  - Program 88 (Bank 0): Cowssitura Warm Pad (sustained harmonic reference pad)
  - Program 115 (Bank 0): Cowssitura Studio Woodblock (crisp breath/beat metronome)

Verified against the SoundFont 2.01 RIFF/sfbk specification for `rustysynth`.
"""

import math
import struct
from pathlib import Path

SAMPLE_RATE = 48000


def clamp16(val: float) -> int:
    v = int(round(val * 32767.0))
    return max(-32768, min(32767, v))


def midi_to_hz(midi: int) -> float:
    return 440.0 * (2.0 ** ((midi - 69) / 12.0))


def synth_piano_sample(midi: int) -> tuple[list[int], int, int]:
    """
    Synthesize a warm, studio-piano sample with natural harmonic richness,
    subtle hammer transient, and an exact zero-crossing loop region for sustain.
    Returns (pcm16_samples, loop_start, loop_end).
    """
    f0 = midi_to_hz(midi)
    period = SAMPLE_RATE / f0

    # Attack + body before loop (~0.55 s) + exact integer-cycle loop (~0.40 s)
    pre_loop_cycles = max(16, int(round(0.45 * f0)))
    loop_cycles = max(12, int(round(0.35 * f0)))

    loop_start = int(round(pre_loop_cycles * period))
    loop_len = int(round(loop_cycles * period))
    loop_end = loop_start + loop_len
    total_len = loop_end + 64

    # Brightness rolls off gently in higher registers like a real grand piano
    max_harm = min(14, int((SAMPLE_RATE * 0.42) / f0))
    in_harm = 0.00018 * (1.0 + (midi - 36) / 60.0)

    phases = [0.0] * (max_harm + 1)
    ramp_end = max(1, loop_start - int(period * 4))
    ramp_start = max(0, ramp_end - int(period * 6))

    samples: list[int] = []
    for n in range(total_len):
        t = n / SAMPLE_RATE
        # Smooth 4 ms hammer attack
        attack = min(1.0, t / 0.004)
        # Subtle initial body decay that flattens smoothly into loop region
        body_env = 0.45 + 0.55 * math.exp(-t * 2.2)

        # Smoothly ramp inharmonicity to 0 before loop_start and integrate phase continuously
        # so there is never a mid-note phase discontinuity click.
        if n >= ramp_end:
            inharm_blend = 0.0
        elif n <= ramp_start:
            inharm_blend = 1.0
        else:
            inharm_blend = 1.0 - (n - ramp_start) / max(1, ramp_end - ramp_start)

        val = 0.0
        for h in range(1, max_harm + 1):
            # Piano-like harmonic decay: higher harmonics fade faster during attack
            h_amp = (1.0 / (h ** 1.35))
            if h > 1:
                h_decay = 0.25 + 0.75 * math.exp(-t * (0.8 + 0.45 * h))
            else:
                h_decay = 1.0
            freq = f0 * h * (1.0 + inharm_blend * (math.sqrt(1.0 + in_harm * h * h) - 1.0))
            val += h_amp * h_decay * math.sin(phases[h])
            phases[h] += 2.0 * math.pi * freq / SAMPLE_RATE

        # Gentle warm saturation
        y = math.tanh(val * 0.55) * attack * body_env
        samples.append(clamp16(y * 0.85))

    # Crossfade the last 2 periods of the loop with loop_start for click-free sustain
    xfade = min(int(round(period * 2)), loop_len // 4)
    if xfade > 8:
        for k in range(xfade):
            alpha = k / xfade
            idx_end = loop_end - xfade + k
            idx_start = loop_start - xfade + k
            if idx_start >= 0:
                blended = (1.0 - alpha) * samples[idx_end] + alpha * samples[idx_start]
                samples[idx_end] = max(-32768, min(32767, int(round(blended))))

    return samples, loop_start, loop_end


def synth_pad_sample(midi: int) -> tuple[list[int], int, int]:
    """Warm, steady harmonic pad ideal for ear-training chord contexts."""
    f0 = midi_to_hz(midi)
    period = SAMPLE_RATE / f0
    pre_cycles = max(8, int(round(0.20 * f0)))
    loop_cycles = max(16, int(round(0.40 * f0)))
    loop_start = int(round(pre_cycles * period))
    loop_end = loop_start + int(round(loop_cycles * period))
    total_len = loop_end + 64

    harmonics = [(1, 0.65), (2, 0.24), (3, 0.12), (4, 0.05), (5, 0.025)]
    samples = []
    for n in range(total_len):
        t = n / SAMPLE_RATE
        attack = min(1.0, t / 0.04)
        val = sum(a * math.sin(2.0 * math.pi * f0 * h * t) for h, a in harmonics)
        samples.append(clamp16(val * attack * 0.72))
    return samples, loop_start, loop_end


def synth_woodblock_sample() -> tuple[list[int], int, int]:
    """Crisp, short wooden studio metronome click (non-pitched woody resonance)."""
    length = int(0.085 * SAMPLE_RATE)
    samples = []
    for n in range(length):
        t = n / SAMPLE_RATE
        env = math.exp(-t * 68.0) * min(1.0, t / 0.0012)
        val = (
            0.65 * math.sin(2.0 * math.pi * 1180.0 * t)
            + 0.35 * math.sin(2.0 * math.pi * 1940.0 * t)
            + 0.20 * math.sin(2.0 * math.pi * 3120.0 * t)
        )
        samples.append(clamp16(val * env * 0.90))
    return samples, 0, length - 1


def pad_even(data: bytes) -> bytes:
    return data + (b"\x00" if len(data) % 2 == 1 else b"")


def chunk(fourcc: bytes, payload: bytes) -> bytes:
    payload_padded = pad_even(payload)
    return fourcc + struct.pack("<I", len(payload)) + payload_padded


def list_chunk(list_type: bytes, subchunks: list[bytes]) -> bytes:
    body = list_type + b"".join(subchunks)
    return chunk(b"LIST", body)


def fixed_str(s: str, length: int = 20) -> bytes:
    b = s.encode("ascii", errors="ignore")[: length - 1]
    return b + b"\x00" * (length - len(b))


def timecents(seconds: float) -> int:
    return max(-12000, min(8000, int(round(1200.0 * math.log2(max(seconds, 1e-4))))))


def build_sf2(output_path: Path) -> None:
    smpl_data = bytearray()
    shdrs = []

    def add_sample(name: str, pcm: list[int], loop_start: int, loop_end: int, orig_pitch: int) -> int:
        idx = len(shdrs)
        start_sample = len(smpl_data) // 2
        for s in pcm:
            smpl_data.extend(struct.pack("<h", s))
        end_sample = len(smpl_data) // 2
        # SF2 spec requires 46 zero sample points after each sample
        smpl_data.extend(b"\x00" * (46 * 2))
        shdrs.append(
            (
                name,
                start_sample,
                end_sample,
                start_sample + loop_start,
                start_sample + loop_end,
                SAMPLE_RATE,
                orig_pitch,
                0,
                0,
                1,  # monoSample
            )
        )
        return idx

    # 1. Multi-sampled Studio Piano zones across C2..C6 (every 6 semitones -> <= 3 st pitch shift!)
    piano_roots = [36, 42, 48, 54, 60, 66, 72, 78, 84]
    piano_zones = []
    for i, root in enumerate(piano_roots):
        pcm, ls, le = synth_piano_sample(root)
        sid = add_sample(f"Piano_{root}", pcm, ls, le, root)
        lo = 0 if i == 0 else (piano_roots[i - 1] + root) // 2 + 1
        hi = 127 if i == len(piano_roots) - 1 else (root + piano_roots[i + 1]) // 2
        piano_zones.append((lo, hi, sid))

    # 2. Warm Harmonic Pad zones across C2..C5
    pad_roots = [36, 48, 60, 72]
    pad_zones = []
    for i, root in enumerate(pad_roots):
        pcm, ls, le = synth_pad_sample(root)
        sid = add_sample(f"Pad_{root}", pcm, ls, le, root)
        lo = 0 if i == 0 else (pad_roots[i - 1] + root) // 2 + 1
        hi = 127 if i == len(pad_roots) - 1 else (root + pad_roots[i + 1]) // 2
        pad_zones.append((lo, hi, sid))

    # 3. Studio Woodblock metronome
    wb_pcm, wb_ls, wb_le = synth_woodblock_sample()
    wb_sid = add_sample("Woodblock", wb_pcm, wb_ls, wb_le, 76)

    # Instruments & IBAG / IGEN
    insts = []
    ibags = []
    igens = []

    def add_instrument(name: str, zones: list[list[tuple[int, int]]]) -> int:
        idx = len(insts)
        insts.append((name, len(ibags)))
        for z_gens in zones:
            ibags.append((len(igens), 0))
            for oper, amt in z_gens:
                igens.append((oper, amt))
        return idx

    # Piano instrument: fast attack, realistic decay + soft release + looped sustain
    # SF2 VolEnv generator IDs: 33=delay, 34=attack, 35=hold, 36=decay, 37=sustain, 38=release
    piano_inst_zones = []
    for lo, hi, sid in piano_zones:
        key_range = (lo & 0xFF) | ((hi & 0xFF) << 8)
        piano_inst_zones.append(
            [
                (43, key_range),          # keyRange
                (34, timecents(0.003)),   # attackVolEnv (3 ms crisp piano hammer)
                (36, timecents(2.6)),     # decayVolEnv (~2.6 s piano body decay)
                (37, 420),                # sustainVolEnv (-42 dB tail)
                (38, timecents(0.38)),    # releaseVolEnv (natural damper release)
                (54, 1),                  # sampleModes = loop continuously
                (53, sid),                # sampleID (must be last)
            ]
        )
    piano_inst_idx = add_instrument("Studio Piano", piano_inst_zones)

    # Warm Pad instrument: smooth attack, infinite sustain, gentle release
    pad_inst_zones = []
    for lo, hi, sid in pad_zones:
        key_range = (lo & 0xFF) | ((hi & 0xFF) << 8)
        pad_inst_zones.append(
            [
                (43, key_range),
                (34, timecents(0.08)),    # attackVolEnv (80 ms warm swell)
                (37, 0),                  # sustainVolEnv = 0 cB (full sustain)
                (38, timecents(0.45)),    # releaseVolEnv
                (54, 1),                  # loop
                (53, sid),
            ]
        )
    pad_inst_idx = add_instrument("Warm Pad", pad_inst_zones)

    # Woodblock instrument: one-shot percussive click
    wb_inst_idx = add_instrument(
        "Studio Woodblock",
        [
            [
                (43, 0 | (127 << 8)),
                (38, timecents(0.08)),
                (54, 0),  # no loop
                (53, wb_sid),
            ]
        ],
    )

    # Presets: Program 0 (Piano), Program 88 (Warm Pad), Program 115 (Woodblock)
    phdrs = [
        ("Studio Piano", 0, 0, 0),
        ("Warm Pad", 88, 0, 1),
        ("Studio Woodblock", 115, 0, 2),
    ]
    pbags = [(0, 0), (1, 0), (2, 0)]
    pgens = [
        (41, piano_inst_idx),
        (41, pad_inst_idx),
        (41, wb_inst_idx),
    ]

    # Pack pdta subchunks with mandatory terminal records
    phdr_bytes = bytearray()
    for name, preset, bank, bag_ndx in phdrs:
        phdr_bytes.extend(struct.pack("<20sHHHIII", fixed_str(name), preset, bank, bag_ndx, 0, 0, 0))
    phdr_bytes.extend(struct.pack("<20sHHHIII", fixed_str("EOP"), 0, 0, len(pbags), 0, 0, 0))

    pbag_bytes = bytearray()
    for gndx, mndx in pbags:
        pbag_bytes.extend(struct.pack("<HH", gndx, mndx))
    pbag_bytes.extend(struct.pack("<HH", len(pgens), 0))

    pmod_bytes = struct.pack("<HHhHH", 0, 0, 0, 0, 0)

    pgen_bytes = bytearray()
    for oper, amt in pgens:
        pgen_bytes.extend(struct.pack("<HH", oper, amt & 0xFFFF))
    pgen_bytes.extend(struct.pack("<HH", 0, 0))

    inst_bytes = bytearray()
    for name, bag_ndx in insts:
        inst_bytes.extend(struct.pack("<20sH", fixed_str(name), bag_ndx))
    inst_bytes.extend(struct.pack("<20sH", fixed_str("EOI"), len(ibags)))

    ibag_bytes = bytearray()
    for gndx, mndx in ibags:
        ibag_bytes.extend(struct.pack("<HH", gndx, mndx))
    ibag_bytes.extend(struct.pack("<HH", len(igens), 0))

    imod_bytes = struct.pack("<HHhHH", 0, 0, 0, 0, 0)

    igen_bytes = bytearray()
    for oper, amt in igens:
        igen_bytes.extend(struct.pack("<HH", oper, amt & 0xFFFF))
    igen_bytes.extend(struct.pack("<HH", 0, 0))

    shdr_bytes = bytearray()
    for (name, start, end, ls, le, sr, pitch, corr, link, stype) in shdrs:
        shdr_bytes.extend(
            struct.pack("<20sIIIIIBbHH", fixed_str(name), start, end, ls, le, sr, pitch, corr, link, stype)
        )
    shdr_bytes.extend(struct.pack("<20sIIIIIBbHH", fixed_str("EOS"), 0, 0, 0, 0, 0, 0, 0, 0, 0))

    info_list = list_chunk(
        b"INFO",
        [
            chunk(b"ifil", struct.pack("<HH", 2, 1)),
            chunk(b"isng", b"EMU8000\x00"),
            chunk(b"INAM", b"Cowssitura Studio Piano\x00"),
        ],
    )
    sdta_list = list_chunk(b"sdta", [chunk(b"smpl", bytes(smpl_data))])
    pdta_list = list_chunk(
        b"pdta",
        [
            chunk(b"phdr", bytes(phdr_bytes)),
            chunk(b"pbag", bytes(pbag_bytes)),
            chunk(b"pmod", pmod_bytes),
            chunk(b"pgen", bytes(pgen_bytes)),
            chunk(b"inst", bytes(inst_bytes)),
            chunk(b"ibag", bytes(ibag_bytes)),
            chunk(b"imod", imod_bytes),
            chunk(b"igen", bytes(igen_bytes)),
            chunk(b"shdr", bytes(shdr_bytes)),
        ],
    )

    riff_body = b"sfbk" + info_list + sdta_list + pdta_list
    sf2_bytes = b"RIFF" + struct.pack("<I", len(riff_body)) + riff_body

    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_bytes(sf2_bytes)
    print(f"Generated {output_path} ({len(sf2_bytes) / 1024:.1f} KB, {len(shdrs)} samples)")


if __name__ == "__main__":
    root = Path(__file__).resolve().parent.parent
    out = root / "assets" / "soundfonts" / "cowssitura_studio_piano.sf2"
    build_sf2(out)
