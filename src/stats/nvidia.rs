//! NVML is loaded at runtime, only for the selected NVIDIA adapter.
use nvml_wrapper::{
    Device,
    enum_wrappers::device::{Clock, TemperatureSensor},
};

#[derive(Default)]
pub(super) struct Metrics {
    pub load: Option<f32>,
    pub mhz: Option<f32>,
    pub used: Option<u64>,
    pub total: Option<u64>,
    pub temperature: Option<f32>,
    pub fan: Option<f32>,
    pub power: Option<f32>,
}

pub(super) fn read(device: &Device<'_>, details: bool) -> Metrics {
    // Treat each optional driver operation independently. Many laptops report
    // utilization but delegate cooling and power management to the embedded controller.
    let mut metrics = Metrics {
        load: device
            .utilization_rates()
            .ok()
            .filter(|rates| rates.gpu <= 100)
            .map(|rates| rates.gpu as f32),
        ..Default::default()
    };
    if !details {
        return metrics;
    }
    if let Ok(info) = device.memory_info()
        && info.total > 0
        && info.used <= info.total
    {
        metrics.used = Some(info.used);
        metrics.total = Some(info.total);
    }
    metrics.mhz = device
        .clock_info(Clock::Graphics)
        .ok()
        .filter(|n| (1..=20_000).contains(n))
        .map(|n| n as f32);
    metrics.temperature = device
        .temperature(TemperatureSensor::Gpu)
        .ok()
        .filter(|n| (1..=150).contains(n))
        .map(|n| n as f32);
    metrics.power = device
        .power_usage()
        .ok()
        .filter(|&n| n <= 5_000_000)
        .map(|n| n as f32 / 1000.);
    // fan_speed() reports a percentage. Only the RPM API is a tachometer.
    metrics.fan = (0..device.num_fans().unwrap_or(1).min(16))
        .filter_map(|i| device.fan_speed_rpm(i).ok())
        .filter(|&rpm| rpm < 65535)
        .max()
        .map(|rpm| rpm as f32);
    metrics
}
