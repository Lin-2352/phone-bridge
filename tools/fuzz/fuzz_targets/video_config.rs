//! A video stream (screen and camera): the splitter that cuts it into records, and its configuration record.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = pb_video::Config::decode(data);
    let mut stream = pb_video::record::Decoder::new();
    let _ = stream.push(data);
});
