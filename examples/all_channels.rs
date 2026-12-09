#[cfg(not(feature = "async"))]
fn main() {
    use ads1x1x::{channel, Ads1x1x, TargetAddr};
    use linux_embedded_hal::I2cdev;
    use nb::block;

    let dev = I2cdev::new("/dev/i2c-1").unwrap();
    let mut adc = Ads1x1x::new_ads1015(dev, TargetAddr::default());
    let values = [
        block!(adc.read(channel::SingleA0)).unwrap(),
        block!(adc.read(channel::SingleA1)).unwrap(),
        block!(adc.read(channel::SingleA2)).unwrap(),
        block!(adc.read(channel::SingleA3)).unwrap(),
    ];
    for (channel, value) in values.iter().enumerate() {
        println!("Channel {}: {}", channel, value);
    }
    // get I2C device back
    let _dev = adc.destroy_ads1015();
}

#[cfg(feature = "async")]
fn main() {
    panic!("Feature `async` must NOT be enabled to run this example.");
}
