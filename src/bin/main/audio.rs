//! Set-up of the codec and of the microphones.

use board_model::{mic, tone};
use embassy_time::Timer;
use es7210::{CodecConfig, Es7210, I2sBits, I2sFormat, MicBias, MicGain};
use es8311::{ClockConfig, Es8311, Resolution};
use esp_hal::{Blocking, delay::Delay, i2c::master::I2c};
use log::{error, info};

use crate::axp2101;

const SAMPLE_RATE: u32 = tone::SAMPLE_RATE;
const MCLK_RATIO: u32 = 256;

/// Sets up the ES8311 codec and the ES7210 microphones. A failure is logged.
pub async fn init(bus: &mut I2c<'static, Blocking>) {
    init_codec(bus).await;
    init_mics(bus);
}

async fn init_codec(i2c: &mut I2c<'static, Blocking>) {
    // An empty read buffer is a plain write, which `set_aldo1` uses.
    let mut read = async |addr, write: &[u8], data: &mut [u8]| {
        if data.is_empty() {
            i2c.write(addr, write)
        } else {
            i2c.write_read(addr, write, data)
        }
    };
    let power = async {
        // ALDO1 is off after a deep sleep: switch it on before the check below. A failure is
        // logged, and `tone::powered` then keeps the audio off.
        match axp2101::set_aldo1(&mut read, true).await {
            Ok(true) => {
                info!("Audio: ALDO1 switched back on");
                Timer::after_millis(10).await;
            }
            Ok(false) => {}
            Err(err) => error!("Audio: could not switch ALDO1 on: {err:?}"),
        }
        axp2101::probe(&mut read).await?;
        axp2101::sample(&mut read).await
    }
    .await;
    match power {
        Ok(sample) if tone::powered(sample.aldo1_enabled, sample.aldo1_setpoint_mv) => {}
        Ok(sample) => {
            error!("Audio: unexpected ALDO1 configuration: {sample}");
            return;
        }
        Err(err) => {
            error!("Audio: could not read ALDO1 configuration: {err:?}");
            return;
        }
    }

    let codec = Es8311::new(0x18);
    let clocks = ClockConfig {
        mclk_inverted: false,
        sclk_inverted: false,
        mclk_from_mclk_pin: true,
        mclk_frequency: SAMPLE_RATE * MCLK_RATIO,
        sample_frequency: SAMPLE_RATE,
    };
    let result = codec
        .init(
            i2c,
            &clocks,
            Resolution::Bits16,
            Resolution::Bits16,
            &mut Delay::new(),
        )
        // The driver maps 80% to DAC register 0xCB (+6 dB).
        .and_then(|()| codec.volume_set(i2c, 80, None));
    if let Err(err) = &result {
        error!("ES8311: initialization failed: {err:?}");
    }
}

fn init_mics(bus: &mut I2c<'static, Blocking>) {
    let codec = Es7210::new(0x40);
    let config = CodecConfig {
        sample_rate_hz: SAMPLE_RATE,
        mclk_ratio: MCLK_RATIO,
        i2s_format: I2sFormat::I2S,
        bit_width: I2sBits::Bits16,
        mic_bias: MicBias::V2_55,
        mic_gain: MicGain::Gain18dB,
        tdm_enable: false,
    };
    // The generic driver powers all four PGAs. Apply the BSP stereo selection before restart.
    let gain = config.mic_gain as u8;
    let result = codec.config_codec(bus, &config).and_then(|()| {
        mic::activate_pair(gain, |pair| bus.write(0x40u8, &pair)).map_err(es7210::Error::I2c)?;
        codec.enable(bus)
    });
    if let Err(err) = result {
        error!("ES7210: initialization failed: {err:?}");
    }
}
