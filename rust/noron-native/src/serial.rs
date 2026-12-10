//! Serial transport (`serialport` crate) for `/dev/mai_touch` and `/dev/mai_led`.

use crate::protocol::{
    encode_led_set_all_packets, TouchStreamParser, LED_BAUDRATE, TOUCH_BAUDRATE,
};
use serialport::{ClearBuffer, SerialPort};
use std::io::{ErrorKind, Read, Write};
use std::thread;
use std::time::Duration;

pub struct TouchSerialClient {
    port: Box<dyn SerialPort>,
    parser: TouchStreamParser,
}

impl TouchSerialClient {
    pub fn open(path: &str, timeout: Duration) -> Result<Self, serialport::Error> {
        let mut port = serialport::new(path, TOUCH_BAUDRATE)
            .timeout(timeout)
            .open()?;
        // Space init commands without calling tcdrain()/flush(), which can block on usbserial_generic.
        let _ = port.write_all(b"{HALT}");
        thread::sleep(Duration::from_millis(20));
        let _ = port.write_all(b"{RSET}");
        thread::sleep(Duration::from_millis(20));
        let _ = port.write_all(b"{STAT}");
        let _ = port.clear(ClearBuffer::Input);
        Ok(Self {
            port,
            parser: TouchStreamParser::new(),
        })
    }

    pub fn read_frames(&mut self) -> Result<Vec<Vec<&'static str>>, std::io::Error> {
        let mut buf = [0u8; 4096];
        match self.port.read(&mut buf) {
            Ok(n) if n > 0 => Ok(self.parser.feed(&buf[..n])),
            Ok(_) => Ok(Vec::new()),
            Err(err) if err.kind() == ErrorKind::TimedOut => Ok(Vec::new()),
            Err(err) => Err(err),
        }
    }

    /// Drain all currently buffered touch frames and return only the newest one.
    pub fn read_latest_frame(&mut self) -> Result<Option<Vec<&'static str>>, std::io::Error> {
        Ok(self.read_frames()?.pop())
    }
}

impl Drop for TouchSerialClient {
    fn drop(&mut self) {
        let _ = self.port.write_all(b"{HALT}");
        let _ = self.port.clear(ClearBuffer::All);
    }
}

pub struct LedSerialClient {
    port: Box<dyn SerialPort>,
}

impl LedSerialClient {
    pub fn open(path: &str) -> Result<Self, serialport::Error> {
        let port = serialport::new(path, LED_BAUDRATE)
            .timeout(Duration::from_millis(500))
            .open()?;
        Ok(Self { port })
    }

    pub fn set_color(&mut self, r: u8, g: u8, b: u8) -> Result<(), std::io::Error> {
        let (set_pkt, commit_pkt) = encode_led_set_all_packets(r, g, b);
        self.port.write_all(&set_pkt)?;
        self.port.flush()?;
        thread::sleep(Duration::from_millis(10));
        self.port.write_all(&commit_pkt)?;
        self.port.flush()?;
        Ok(())
    }
}
