#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| rack_fuzz::envelope(data));
