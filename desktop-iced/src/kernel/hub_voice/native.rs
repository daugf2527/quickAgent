//! WASAPI/CoreAudio. Adapt the default device rate to 16 kHz mono, on an audio owner thread.
use super::*;
use cpal::{
    Device, SampleFormat, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};

pub(super) fn start(
    ctrl: Arc<Control>,
    tx: mpsc::Sender<Audio>,
    rx: mpsc::Receiver<Audio>,
    fail: mpsc::UnboundedSender<String>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("hub-audio".into())
        .spawn(move || {
            if let Err(e) = run(ctrl, tx, rx, fail.clone()) {
                let _ = fail.send(e);
            }
        })
        .map_err(|_| "无法启动音频线程")?;
    Ok(())
}
fn run(
    ctrl: Arc<Control>,
    tx: mpsc::Sender<Audio>,
    rx: mpsc::Receiver<Audio>,
    fail: mpsc::UnboundedSender<String>,
) -> Result<(), String> {
    let host = cpal::default_host();
    let mic = host.default_input_device().ok_or("找不到麦克风")?;
    let speaker = host.default_output_device().ok_or("找不到扬声器")?;
    let ic = mic.default_input_config().map_err(|e| e.to_string())?;
    let oc = speaker.default_output_config().map_err(|e| e.to_string())?;
    if ctrl.stopped.load(Ordering::Acquire) {
        return Ok(());
    }
    let input = match ic.sample_format() {
        SampleFormat::F32 => capture::<f32>(mic, ic.into(), tx, ctrl.clone(), fail.clone()),
        SampleFormat::I16 => capture::<i16>(mic, ic.into(), tx, ctrl.clone(), fail.clone()),
        _ => return Err("请将麦克风设为浮点或 16 位格式".into()),
    }?;
    let output = match oc.sample_format() {
        SampleFormat::F32 => play::<f32>(speaker, oc.into(), rx, fail),
        SampleFormat::I16 => play::<i16>(speaker, oc.into(), rx, fail),
        _ => return Err("请将扬声器设为浮点或 16 位格式".into()),
    }?;
    output.play().map_err(|e| e.to_string())?;
    input.play().map_err(|e| e.to_string())?;
    while !ctrl.stopped.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}
fn capture<T: cpal::SizedSample>(
    device: Device,
    config: StreamConfig,
    tx: mpsc::Sender<Audio>,
    ctrl: Arc<Control>,
    fail: mpsc::UnboundedSender<String>,
) -> Result<Stream, String>
where
    f32: cpal::FromSample<T>,
{
    let (rate, channels) = (config.sample_rate, config.channels as usize);
    let mut phase = 0;
    let mut frame = Vec::with_capacity(FRAME);
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                if ctrl.muted.load(Ordering::Relaxed) {
                    frame.clear();
                    return;
                }
                for row in data.chunks_exact(channels) {
                    phase += 16000;
                    while phase >= rate {
                        phase -= rate;
                        let value: f32 = row[0].to_sample();
                        frame.extend_from_slice(&((value * 32767.0) as i16).to_le_bytes());
                        if frame.len() == FRAME {
                            let _ = tx
                                .try_send(std::mem::replace(&mut frame, Vec::with_capacity(FRAME)));
                        }
                    }
                }
            },
            move |e| {
                let _ = fail.send(e.to_string());
            },
            None,
        )
        .map_err(|e| e.to_string())
}
fn play<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: Device,
    config: StreamConfig,
    mut rx: mpsc::Receiver<Audio>,
    fail: mpsc::UnboundedSender<String>,
) -> Result<Stream, String> {
    let (rate, channels) = (config.sample_rate, config.channels as usize);
    let mut phase = rate;
    let mut packet = Vec::<u8>::new();
    let mut offset = 0;
    let mut value = 0.0f32;
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                for row in data.chunks_exact_mut(channels) {
                    while phase >= rate {
                        phase -= rate;
                        if offset >= packet.len() {
                            packet = rx.try_recv().unwrap_or_default();
                            offset = 0;
                        }
                        value = if packet.is_empty() {
                            0.0
                        } else {
                            let s = i16::from_le_bytes([packet[offset], packet[offset + 1]]);
                            offset += 2;
                            s as f32 / 32768.0
                        };
                    }
                    row.fill(T::from_sample(value));
                    phase += 16000;
                }
            },
            move |e| {
                let _ = fail.send(e.to_string());
            },
            None,
        )
        .map_err(|e| e.to_string())
}
