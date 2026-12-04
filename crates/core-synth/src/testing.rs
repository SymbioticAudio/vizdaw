//! A tiny SoundFont built in code, for tests here and in other crates
//! (feature `testing`). Each preset loops one cycle of a sine whose length
//! sets its own pitch, so a test tells the presets apart by measuring the
//! pitch.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

/// The tiny font's sample rate: at 48 kHz the player plays its samples
/// unresampled.
const RATE: u32 = 48_000;

/// Every preset's root key: note 60 plays the sample at its own pitch.
const ROOT_KEY: u8 = 60;

/// The tiny font's presets: `(bank, program, the pitch of note 60 in Hz)`.
/// Bank 0 holds programs 0, 33, 80 and 89; bank 128 (the drum kit) program 0.
pub const TINY_PRESETS: [(u16, u16, f64); 5] = [
    (0, 0, 480.0),
    (0, 33, 240.0),
    (0, 80, 640.0),
    (0, 89, 320.0),
    (128, 0, 800.0),
];

/// Zero samples after each sample, as the SoundFont format asks.
const GUARD: usize = 46;

/// The tiny font as SF2 bytes: one instrument and one sample per entry of
/// [`TINY_PRESETS`], each a looped one-cycle sine at root key 60.
pub fn tiny_font() -> Vec<u8> {
    let mut smpl: Vec<i16> = Vec::new();
    let mut shdr = Vec::new();
    for (i, &(_, _, hz)) in TINY_PRESETS.iter().enumerate() {
        let period = (f64::from(RATE) / hz).round() as usize;
        let start = smpl.len() as u32;
        for k in 0..period {
            let phase = std::f64::consts::TAU * k as f64 / period as f64;
            smpl.push((phase.sin() * 16_000.0).round() as i16);
        }
        let end = smpl.len() as u32;
        smpl.extend(std::iter::repeat_n(0, GUARD));
        shdr.extend(sample_header(&format!("wave{i}"), start, end, start, end));
    }
    shdr.extend(sample_header("EOS", 0, 0, 0, 0));

    let n = TINY_PRESETS.len() as u16;
    let mut phdr = Vec::new();
    let mut pbag = Vec::new();
    let mut pgen = Vec::new();
    let mut inst = Vec::new();
    let mut ibag = Vec::new();
    let mut igen = Vec::new();
    for (i, &(bank, program, _)) in TINY_PRESETS.iter().enumerate() {
        let i = i as u16;
        phdr.extend(name20(&format!("preset{i}")));
        phdr.extend(program.to_le_bytes());
        phdr.extend(bank.to_le_bytes());
        phdr.extend(i.to_le_bytes()); // bag index
        phdr.extend([0u8; 12]); // library, genre, morphology
        pbag.extend(bag(i, 0));
        pgen.extend(generator(41, i)); // instrument

        inst.extend(name20(&format!("inst{i}")));
        inst.extend(i.to_le_bytes()); // bag index
        ibag.extend(bag(2 * i, 0));
        igen.extend(generator(54, 1)); // sample modes: loop continuously
        igen.extend(generator(53, i)); // sample ID, always last
    }
    phdr.extend(name20("EOP"));
    phdr.extend([0u8; 4]);
    phdr.extend(n.to_le_bytes());
    phdr.extend([0u8; 12]);
    pbag.extend(bag(n, 0));
    pgen.extend(generator(0, 0));
    inst.extend(name20("EOI"));
    inst.extend(n.to_le_bytes());
    ibag.extend(bag(2 * n, 0));
    igen.extend(generator(0, 0));

    let smpl_bytes: Vec<u8> = smpl.iter().flat_map(|s| s.to_le_bytes()).collect();
    let info = list(
        b"INFO",
        &[chunk(b"ifil", &[2, 0, 1, 0]), chunk(b"INAM", b"tiny\0\0")],
    );
    let sdta = list(b"sdta", &[chunk(b"smpl", &smpl_bytes)]);
    let pdta = list(
        b"pdta",
        &[
            chunk(b"phdr", &phdr),
            chunk(b"pbag", &pbag),
            chunk(b"pmod", &[0u8; 10]),
            chunk(b"pgen", &pgen),
            chunk(b"inst", &inst),
            chunk(b"ibag", &ibag),
            chunk(b"imod", &[0u8; 10]),
            chunk(b"igen", &igen),
            chunk(b"shdr", &shdr),
        ],
    );
    let mut body = b"sfbk".to_vec();
    body.extend(info);
    body.extend(sdta);
    body.extend(pdta);
    chunk(b"RIFF", &body)
}

fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn list(kind: &[u8; 4], chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut data = kind.to_vec();
    for c in chunks {
        data.extend(c);
    }
    chunk(b"LIST", &data)
}

fn name20(name: &str) -> [u8; 20] {
    let mut out = [0u8; 20];
    out[..name.len()].copy_from_slice(name.as_bytes());
    out
}

fn bag(generator_index: u16, modulator_index: u16) -> [u8; 4] {
    let [a, b] = generator_index.to_le_bytes();
    let [c, d] = modulator_index.to_le_bytes();
    [a, b, c, d]
}

fn generator(kind: u16, value: u16) -> [u8; 4] {
    let [a, b] = kind.to_le_bytes();
    let [c, d] = value.to_le_bytes();
    [a, b, c, d]
}

fn sample_header(name: &str, start: u32, end: u32, loop_start: u32, loop_end: u32) -> Vec<u8> {
    let mut out = name20(name).to_vec();
    for v in [start, end, loop_start, loop_end, RATE] {
        out.extend(v.to_le_bytes());
    }
    out.push(ROOT_KEY);
    out.push(0); // pitch correction
    out.extend(0u16.to_le_bytes()); // link
    out.extend(1u16.to_le_bytes()); // mono
    out
}
