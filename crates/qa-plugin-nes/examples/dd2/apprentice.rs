//! Stage 1 action-chunk learning on a frozen V5 visual backbone.
//! Only the collection command reads the gameplay recording. The policy never sees
//! frame indices, emulator state, future observations or the demonstration at test time.
use super::*;
use std::collections::VecDeque;

const CHUNK: usize = 8;
const KEYS: [u8; 6] = [1, 2, 16, 32, 64, 128];
const OBS: usize = 512 + 128 + 64 + 4 * 128 + 64 * 6;
const START: usize = 1172; // canonical start checkpoint + one released controller frame

struct Perception {
    prev: Option<Vec<f32>>,
    history: VecDeque<[f32; SEM_DIM]>,
    controls: VecDeque<u8>,
    idle: bool,
}

impl Perception {
    fn new() -> Self {
        Self {
            prev: None,
            history: VecDeque::new(),
            controls: VecDeque::from([0; 64]),
            idle: true,
        }
    }

    fn observe(&mut self, brain: &VisualBrain, pixels: &[u8]) -> Vec<f32> {
        let cur = downsample_rgba_256x240_to_chw_128x120(pixels);
        let prev = self.prev.as_ref().unwrap_or(&cur);
        let last = self.controls[0];
        let mv = MV9_MASKS.iter().position(|&m| m == last & 240).unwrap_or(0);
        let o = brain.forward_chw(prev, &cur, mv, (last & 3) as usize);
        self.prev = Some(cur);
        let mut x = Vec::with_capacity(OBS);
        for slot in &o.s_vecs[..8] {
            x.extend_from_slice(slot);
        }
        x.extend_from_slice(&o.z_think_sem);
        x.extend_from_slice(&o.x_think);
        for lag in [1, 4, 12, 24] {
            x.extend_from_slice(self.history.get(lag - 1).unwrap_or(&o.z_think_sem));
        }
        self.history.push_front(o.z_think_sem);
        self.history.truncate(24);
        for m in &self.controls {
            x.extend(KEYS.map(|k| if m & k != 0 { 1.0 } else { 0.0 }));
        }
        debug_assert_eq!(x.len(), OBS);
        x
    }

    fn span(&self, first: u8) -> usize {
        // Reconsider each frame while the intro is fading in; no clock input.
        if self.idle && first == 0 { 1 } else { CHUNK }
    }

    fn commit(&mut self, m: u8) {
        self.idle &= m == 0;
        self.controls.push_front(m);
        self.controls.pop_back();
    }
}

fn advance(deck: &mut ControlDeck, m: u8) -> Result<()> {
    apply_mask(deck, m);
    deck.clock_frame()?;
    Ok(())
}

fn intro(deck: &mut ControlDeck) -> Result<()> {
    // Default 1P and dialog advance only, before the street becomes visible.
    // Retain this ROM's menu timing; the policy gets no subsequent schedule.
    const SKIP: [usize; 12] = [
        1010, 1050, 1062, 1073, 1083, 1094, 1104, 1115, 1127, 1139, 1150, 1160,
    ];
    for i in 0..START {
        let start = (793..801).contains(&i) || (944..955).contains(&i);
        let skip = SKIP.iter().any(|&f| (f..f + 4).contains(&i));
        advance(
            deck,
            if start {
                8
            } else if skip {
                3
            } else {
                0
            },
        )?;
    }
    Ok(())
}

fn extract(rom: &[u8], brain: &VisualBrain, demo: &Path, out: &Path) -> Result<()> {
    let masks = load_qarec_masks(demo)?;
    anyhow::ensure!(masks.len() > START + CHUNK, "recording too short");
    let mut deck = new_deck(rom)?;
    intro(&mut deck)?;

    let mut p = Perception::new();
    let mut pos = START;
    let mut rows = 0;
    let mut buf = Vec::new();

    let mut saw_boss = false;
    let mut cleared = false;
    while pos + CHUNK <= masks.len() && !cleared {
        let x = p.observe(brain, deck.frame_buffer());
        for v in x {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        let n = p.span(masks[pos]);
        let mut chunk = [0; CHUNK];
        chunk[..n].copy_from_slice(&masks[pos..pos + n]);
        buf.extend_from_slice(&chunk);
        rows += 1;
        for &m in &chunk[..n] {
            anyhow::ensure!(m & 12 == 0, "demo uses Start/Select during gameplay");
            p.commit(m);
            advance(&mut deck, m)?;

            pos += 1;
            let ram = deck.wram();
            saw_boss |= ram[0x48] >= 200 && ram[0x420] >= 35;
            cleared |= saw_boss && ram[0x37] >= 128;
        }
    }
    anyhow::ensure!(cleared, "not a complete Stage 1 demonstration");
    println!("V5 data: {rows} rows x {OBS} + {CHUNK} bytes; end={pos}");
    std::fs::write(out.join("samples.bin"), buf)?;
    Ok(())
}

struct Head {
    weights: Vec<f32>,
}

impl Head {
    fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read(path)?;
        const PARAMS: usize = 2 * OBS + (OBS + 1) * 384 + 385 * 256 + 257 * CHUNK * 6;
        anyhow::ensure!(
            raw.len() == 8 + PARAMS * 4 && &raw[..8] == b"DD2HEAD1",
            "invalid DD2 head"
        );
        let weights: Vec<_> = raw[8..]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        anyhow::ensure!(weights.iter().all(|v| v.is_finite()), "non-finite head");
        Ok(Self { weights })
    }

    fn predict(&self, mut x: Vec<f32>) -> [u8; CHUNK] {
        let (mu, rest) = self.weights.split_at(OBS);
        let (scale, mut layers) = rest.split_at(OBS);
        for (i, v) in x.iter_mut().enumerate() {
            let bound = if i >= OBS - 384 { 3.0 } else { 6.0 };
            *v = ((*v - mu[i]) * scale[i]).clamp(-bound, bound);
        }
        for size in [384, 256, CHUNK * KEYS.len()] {
            let (w, tail) = layers.split_at(size * x.len());
            let (bias, next) = tail.split_at(size);
            layers = next;
            x = w
                .chunks_exact(x.len())
                .zip(bias)
                .map(|(row, &b)| {
                    let y = b + row.iter().zip(&x).map(|(a, b)| a * b).sum::<f32>();
                    if next.is_empty() { y } else { y.max(0.) }
                })
                .collect();
        }
        let mut seq = [0; CHUNK];
        for (scores, m) in x.chunks_exact(KEYS.len()).zip(&mut seq) {
            for (&s, k) in scores.iter().zip(KEYS) {
                if s > 0. {
                    *m |= k;
                }
            }
            // Preserve raw key transitions in action history exactly as in training.
            // apply_mask writes L then R (U then D); TetaNES resolves overlapping presses.
        }
        seq
    }
}

fn screenshot(deck: &mut ControlDeck, path: PathBuf) -> Result<()> {
    let img: ImageBuffer<Rgba<u8>, _> =
        ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).context("bad frame")?;
    img.save(path)?;
    Ok(())
}

fn evaluate(
    rom: &[u8],
    brain: &VisualBrain,
    head: &Head,
    out: &Path,
    jitter: usize,
) -> Result<bool> {
    let mut deck = new_deck(rom)?;
    intro(&mut deck)?;
    for _ in 0..jitter {
        advance(&mut deck, 0)?;
    }
    let mut p = Perception::new();
    let mut actions = Vec::new();
    let mut report = String::new();
    let mut phase = 0;
    let mut kills = 0;
    let mut seen_boss = false;
    let mut hp = [0; 2];
    let mut clear = false;
    let mut lives = 0;
    let mut decisions = 0;
    let folder = out.join(format!("j{jitter}"));
    std::fs::create_dir_all(&folder)?;
    // Only pixels and previous self-generated actions are passed to the policy.
    'play: while actions.len() < 16000 {
        let seq = head.predict(p.observe(brain, deck.frame_buffer()));
        decisions += 1;
        for &m in &seq[..p.span(seq[0])] {
            p.commit(m);
            advance(&mut deck, m)?;
            actions.push(m);
            // Everything below is an observer, not input to predict or observe.
            let r = deck.wram();
            let before = phase;
            let (d1, d2) = (r[0xd1], r[0xd2]);
            match phase {
                0 if d1 == 2 => phase = 1,
                1 if d2 >= 165 => phase = 2,
                2 if (80..=135).contains(&d2) && r[0x41e] > 0 => phase = 3,
                3 if r[0x48] >= 100 => phase = 4,
                _ => (),
            }
            let cur = [r[0x420], r[0x421]];
            for j in 0..2 {
                if hp[j] > 0 && cur[j] == 0 {
                    kills += 1;
                }
            }
            if phase == 4 && r[0x48] >= 200 && cur.contains(&40) {
                seen_boss = true;
            }
            if seen_boss && cur == [0, 0] && r[0x37] >= 128 && r[0x41e] > 0 {
                clear = true;
            }
            if before != phase
                || cur != hp
                || r[0x432] != lives
                || clear
                || actions.len() % 600 == 0
            {
                report += &format!(
                    "frame={} phase={phase} flag={:02x} enemies={cur:?} hp={} lives={} zero_transitions={kills}\n",
                    actions.len(),
                    r[0x37],
                    r[0x41e],
                    r[0x432]
                );
            }
            lives = r[0x432];
            hp = cur;
            if before != phase
                || actions.len() == 300
                || actions.len() == 8500
                || actions.len() == 9500
            {
                screenshot(
                    &mut deck,
                    folder.join(format!("frame_{}.png", actions.len())),
                )?;
            }
            if clear {
                break 'play;
            }
        }
    }
    screenshot(&mut deck, folder.join("end.png"))?;
    // The palette-dependent skyline detector is not a reliable transition signal
    // across ROMs. Require the clear latch to reset, new scroll area, restored HP,
    // re-spawned enemies and visible HUD for consecutive frames after both bosses.
    let mut next_area_frames = 0;
    if clear {
        for i in 1..=1800 {
            advance(&mut deck, 0)?;
            if i == 400 {
                screenshot(&mut deck, folder.join("transition.png"))?;
            }
            let r = deck.wram();
            let reset = r[0x37] == 0
                && r[0xd1] == 0
                && r[0x41e] > 0
                && r[0x432] > 0
                && (r[0x420] > 0 || r[0x421] > 0);
            if reset && hud_p1_visible(deck.frame_buffer()) {
                next_area_frames += 1;
            } else {
                next_area_frames = 0;
            }
            if i % 200 == 0 || next_area_frames == 60 {
                let r = deck.wram();
                report += &format!(
                    "post_clear={i} flag={:02x} scroll={:?} enemies={:?} hp={} lives={} active_frames={next_area_frames}\n",
                    r[0x37],
                    &r[0xd0..=0xd2],
                    &r[0x420..=0x421],
                    r[0x41e],
                    r[0x432]
                );
            }
            if next_area_frames == 60 {
                screenshot(&mut deck, folder.join("stage2.png"))?;
                break;
            }
        }
    }
    let stage2 = next_area_frames == 60;
    let first = actions.iter().position(|m| *m != 0);
    let summary = format!(
        "jitter={jitter} decisions={decisions} frames={} first_action={first:?} phase={phase} boss={seen_boss} flag_clear={clear} next_area_active={stage2} lives={lives}",
        actions.len()
    );
    println!("{summary}");
    std::fs::write(folder.join("actions.bin"), actions)?;
    std::fs::write(folder.join("result.log"), report + &summary + "\n")?;
    Ok(clear && stage2)
}

pub(super) fn run(args: &[String]) -> Result<()> {
    anyhow::ensure!(
        args.len() >= 6,
        "mode ROM V5.hvis (recording.qarec | policy.bin) out_dir [jitter...]"
    );
    let rom = std::fs::read(&args[2])?;
    let brain = VisualBrain::load(Path::new(&args[3]))?;
    let out = Path::new(&args[5]);
    std::fs::create_dir_all(out)?;
    if args[1] == "--extract-stage1" {
        return extract(&rom, &brain, Path::new(&args[4]), out);
    }
    let head = Head::load(Path::new(&args[4]))?;
    let mut trials = args[6..]
        .iter()
        .map(|s| s.parse::<usize>())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if trials.is_empty() {
        trials.push(0);
    }
    trials.sort_unstable();
    trials.dedup();
    let outcomes: Result<Vec<_>> = trials
        .par_iter()
        .map(|&j| evaluate(&rom, &brain, &head, out, j))
        .collect();
    let passed = outcomes?.into_iter().filter(|x| *x).count();
    println!("confirmed={passed}/{}", trials.len());
    anyhow::ensure!(passed == trials.len(), "one or more trials not confirmed");
    Ok(())
}
