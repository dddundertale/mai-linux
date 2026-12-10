//! Native Linux libusb (`rusb`) HID control + Interrupt IN transport and Noron client.

use crate::probe::ProbedDevice;
use crate::protocol::{
    decode_keyboard_keys, decode_keys, decode_light_config, decode_mode_info,
    decode_sensitivity_chunk, decode_touch_delay, encode_get_light, encode_get_mode,
    encode_get_sensitivity_chunk, encode_get_touch_delay, encode_set_light, encode_set_mode,
    encode_set_sensitivity_chunks, encode_set_touch_delay, merge_sensitivity_chunks,
    verify_set_sensitivity_ack, CommandSet, DeviceMode, DeviceModel, KeyState, LightConfig,
    ModeInfo, Player, ProtocolError, TouchDelay,
};
use rusb::{Direction, GlobalContext, Recipient, RequestType, TransferType};
use serde::Serialize;
use std::thread;
use std::time::{Duration, Instant};
use thiserror::Error;

const DEFAULT_EP_IN: u8 = 0x83;

#[derive(Debug, Error)]
pub enum HidError {
    #[error("Device {vid:04x}:{pid:04x} has no claimable HID control USB interface")]
    UnsupportedDevice { vid: u16, pid: u16 },
    #[error("USB device {vid:04x}:{pid:04x} (bus {bus} addr {address}) disappeared")]
    DeviceNotFound {
        vid: u16,
        pid: u16,
        bus: u8,
        address: u8,
    },
    #[error("USB error: {0}")]
    Usb(#[from] rusb::Error),
    #[error("Protocol error: {0}")]
    Protocol(#[from] ProtocolError),
}

#[derive(Debug, Clone, Serialize)]
pub struct FullDeviceStatus {
    pub mode_info: ModeInfo,
    pub touch_delay: TouchDelay,
    pub light: LightConfig,
    pub sensitivity: Vec<u16>,
}

/// Direct `rusb` transport for ADX3 vendor HID control (`If#4` IO4 / `If#3` HID / Keyboard vendor interface).
/// Automatically detaches `usbhid` on open and reattaches it on `Drop`.
pub struct Adx3UsbTransport {
    handle: rusb::DeviceHandle<GlobalContext>,
    iface: u8,
    ep_in: u8,
    model: &'static DeviceModel,
    detached: bool,
    claimed: bool,
    kbd_iface: Option<(u8, u8, bool)>,
}

fn find_boot_keyboard_interface(dev: &rusb::Device<GlobalContext>) -> Option<(u8, u8)> {
    let cfg = dev.active_config_descriptor().ok()?;
    for iface in cfg.interfaces() {
        for desc in iface.descriptors() {
            if desc.class_code() == 3 && desc.protocol_code() == 1 {
                for ep in desc.endpoint_descriptors() {
                    if ep.direction() == Direction::In
                        && ep.transfer_type() == TransferType::Interrupt
                    {
                        return Some((iface.number(), ep.address()));
                    }
                }
            }
        }
    }
    None
}

fn find_interrupt_in_endpoint(
    dev: &rusb::Device<GlobalContext>,
    iface_num: u8,
) -> Option<u8> {
    let cfg = dev.active_config_descriptor().ok()?;
    for iface in cfg.interfaces() {
        if iface.number() != iface_num {
            continue;
        }
        for desc in iface.descriptors() {
            for ep in desc.endpoint_descriptors() {
                if ep.direction() == Direction::In
                    && ep.transfer_type() == TransferType::Interrupt
                {
                    return Some(ep.address());
                }
            }
        }
    }
    None
}

impl Adx3UsbTransport {
    pub fn open(probed: &ProbedDevice) -> Result<Self, HidError> {
        let (Some(model), Some(iface)) = (probed.model, probed.usb_interface) else {
            return Err(HidError::UnsupportedDevice {
                vid: probed.vid,
                pid: probed.pid,
            });
        };

        let devices = rusb::devices()?;
        let target = devices
            .iter()
            .find(|d| {
                if d.bus_number() != probed.bus || d.address() != probed.address {
                    return false;
                }
                d.device_descriptor()
                    .map(|desc| desc.vendor_id() == probed.vid && desc.product_id() == probed.pid)
                    .unwrap_or(false)
            })
            .ok_or(HidError::DeviceNotFound {
                vid: probed.vid,
                pid: probed.pid,
                bus: probed.bus,
                address: probed.address,
            })?;

        let ep_in = find_interrupt_in_endpoint(&target, iface).unwrap_or(DEFAULT_EP_IN);
        let handle = target.open()?;
        let detached = match handle.kernel_driver_active(iface) {
            Ok(true) => {
                handle.detach_kernel_driver(iface)?;
                true
            }
            _ => false,
        };

        if let Err(err) = handle.claim_interface(iface) {
            if detached {
                let _ = handle.attach_kernel_driver(iface);
            }
            return Err(HidError::Usb(err));
        }

        let kbd_iface = if model.mode == DeviceMode::Keyboard {
            if let Some((kbd_if, kbd_ep)) = find_boot_keyboard_interface(&target) {
                if kbd_if != iface {
                    let kbd_detached = match handle.kernel_driver_active(kbd_if) {
                        Ok(true) => handle.detach_kernel_driver(kbd_if).is_ok(),
                        _ => false,
                    };
                    if handle.claim_interface(kbd_if).is_ok() {
                        Some((kbd_if, kbd_ep, kbd_detached))
                    } else {
                        if kbd_detached {
                            let _ = handle.attach_kernel_driver(kbd_if);
                        }
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        Ok(Self {
            handle,
            iface,
            ep_in,
            model,
            detached,
            claimed: true,
            kbd_iface,
        })
    }

    pub fn model(&self) -> &'static DeviceModel {
        self.model
    }

    pub fn poll_ep83(&self, count: usize, timeout: Duration) -> Result<Vec<Vec<u8>>, HidError> {
        let mut packets = Vec::new();
        let mut buf = [0u8; 64];
        for _ in 0..count {
            match self.handle.read_interrupt(self.ep_in, &mut buf, timeout) {
                Ok(n) if n > 0 => packets.push(buf[..n].to_vec()),
                Ok(_) => {}
                Err(rusb::Error::Timeout) => break,
                Err(err) => return Err(HidError::Usb(err)),
            }
        }
        Ok(packets)
    }

    pub fn read_interrupt(&self, timeout: Duration) -> Result<Option<Vec<u8>>, HidError> {
        let mut buf = [0u8; 64];
        match self.handle.read_interrupt(self.ep_in, &mut buf, timeout) {
            Ok(n) if n > 0 => Ok(Some(buf[..n].to_vec())),
            Ok(_) | Err(rusb::Error::Timeout) => Ok(None),
            Err(err) => Err(HidError::Usb(err)),
        }
    }

    pub fn read_keyboard_interrupt(&self, timeout: Duration) -> Result<Option<Vec<u8>>, HidError> {
        let Some((_, kbd_ep, _)) = self.kbd_iface else {
            return Ok(None);
        };
        let mut buf = [0u8; 64];
        match self.handle.read_interrupt(kbd_ep, &mut buf, timeout) {
            Ok(n) if n > 0 => Ok(Some(buf[..n].to_vec())),
            Ok(_) | Err(rusb::Error::Timeout) => Ok(None),
            Err(err) => Err(HidError::Usb(err)),
        }
    }

    pub fn send_output_report(&self, payload: &[u8], drain_ms: u64) -> Result<(), HidError> {
        let report_len = self.model.report_len.max(1);
        let mut buf = vec![0u8; report_len];
        if self.model.wire_prepend_out_id {
            buf[0] = self.model.out_id;
            let copy_len = payload.len().min(report_len.saturating_sub(1));
            buf[1..1 + copy_len].copy_from_slice(&payload[..copy_len]);
        } else {
            let copy_len = payload.len().min(report_len);
            buf[..copy_len].copy_from_slice(&payload[..copy_len]);
        }

        let _ = self.poll_ep83(5, Duration::from_millis(20))?;

        let req_type = rusb::request_type(Direction::Out, RequestType::Class, Recipient::Interface);
        let w_value = 0x0200u16 | (self.model.out_id as u16);
        self.handle.write_control(
            req_type,
            0x09,
            w_value,
            self.iface as u16,
            &buf,
            Duration::from_millis(1000),
        )?;

        let deadline = Instant::now() + Duration::from_millis(drain_ms);
        while Instant::now() < deadline {
            let _ = self.poll_ep83(5, Duration::from_millis(20))?;
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    pub fn get_input_report(&self) -> Result<Vec<u8>, HidError> {
        let mut buf = [0u8; 65];
        let req_type = rusb::request_type(Direction::In, RequestType::Class, Recipient::Interface);
        let w_value = 0x0100u16 | (self.model.in_id as u16);
        let n = self.handle.read_control(
            req_type,
            0x01,
            w_value,
            self.iface as u16,
            &mut buf,
            Duration::from_millis(1000),
        )?;
        let len = n.min(64);
        Ok(buf[..len].to_vec())
    }
}

impl Drop for Adx3UsbTransport {
    fn drop(&mut self) {
        if let Some((kbd_if, _, kbd_detached)) = self.kbd_iface.take() {
            let _ = self.handle.release_interface(kbd_if);
            if kbd_detached {
                let _ = self.handle.attach_kernel_driver(kbd_if);
            }
        }
        if self.claimed {
            let _ = self.handle.release_interface(self.iface);
            self.claimed = false;
        }
        if self.detached {
            let _ = self.handle.attach_kernel_driver(self.iface);
            self.detached = false;
        }
    }
}

/// High-level ADX3 configuration and input-test client (OTA intentionally omitted).
pub struct NoronClient {
    transport: Adx3UsbTransport,
    cmd_set: Option<CommandSet>,
}

impl NoronClient {
    pub fn new(transport: Adx3UsbTransport) -> Self {
        Self {
            transport,
            cmd_set: None,
        }
    }

    pub fn transport(&self) -> &Adx3UsbTransport {
        &self.transport
    }

    fn send_and_receive(&self, payload: &[u8], drain_ms: u64) -> Result<Vec<u8>, HidError> {
        self.transport.send_output_report(payload, drain_ms)?;
        self.transport.get_input_report()
    }

    fn commands(&mut self) -> Result<CommandSet, HidError> {
        if let Some(cmd) = self.cmd_set {
            return Ok(cmd);
        }
        let info = self.read_mode()?;
        Ok(info.commands())
    }

    pub fn read_mode(&mut self) -> Result<ModeInfo, HidError> {
        let resp = self.send_and_receive(&encode_get_mode(), 100)?;
        let info = decode_mode_info(&resp)?;
        self.cmd_set = Some(info.commands());
        Ok(info)
    }

    /// Switch controller mode / player. Device disconnects and re-enumerates under the new PID.
    pub fn write_mode(&mut self, player: Player, mode: DeviceMode) -> Result<(), HidError> {
        let cmd = self.commands()?;
        self.transport
            .send_output_report(&encode_set_mode(cmd, player, mode), 50)
    }

    pub fn read_sensitivity(&mut self) -> Result<[u16; 34], HidError> {
        let cmd = self.commands()?;
        let mut chunks = [[0u16; 12]; 3];
        for (i, slot) in chunks.iter_mut().enumerate() {
            let req = encode_get_sensitivity_chunk(cmd, i as u8)?;
            let resp = self.send_and_receive(&req, 100)?;
            *slot = decode_sensitivity_chunk(&resp, i as u8)?;
        }
        Ok(merge_sensitivity_chunks(&chunks))
    }

    pub fn write_sensitivity(&mut self, values: &[u16; 34]) -> Result<(), HidError> {
        let cmd = self.commands()?;
        for (chunk, pkt) in encode_set_sensitivity_chunks(cmd, values)
            .iter()
            .enumerate()
        {
            let resp = self.send_and_receive(pkt, 100)?;
            verify_set_sensitivity_ack(&resp, chunk as u8)?;
        }
        Ok(())
    }

    pub fn read_touch_delay(&mut self) -> Result<TouchDelay, HidError> {
        let cmd = self.commands()?;
        let resp = self.send_and_receive(&encode_get_touch_delay(cmd), 100)?;
        Ok(decode_touch_delay(cmd, &resp)?)
    }

    pub fn write_touch_delay(&mut self, sleep: u8, queue_raw: u8) -> Result<(), HidError> {
        let cmd = self.commands()?;
        self.transport
            .send_output_report(&encode_set_touch_delay(cmd, sleep, queue_raw), 100)
    }

    pub fn read_light(&mut self) -> Result<LightConfig, HidError> {
        let cmd = self.commands()?;
        let resp = self.send_and_receive(&encode_get_light(cmd), 100)?;
        Ok(decode_light_config(&resp)?)
    }

    pub fn write_light(&mut self, brightness: u8, color: [u8; 3]) -> Result<(), HidError> {
        let cmd = self.commands()?;
        self.transport
            .send_output_report(&encode_set_light(cmd, brightness, color), 100)
    }

    pub fn read_keys(&self, timeout: Duration) -> Result<Option<KeyState>, HidError> {
        if self.transport.model().mode == DeviceMode::Keyboard {
            if let Some(pkt) = self.transport.read_keyboard_interrupt(timeout)? {
                return Ok(decode_keyboard_keys(&pkt, self.transport.model().player));
            }
            return Ok(None);
        }
        let Some(pkt) = self.transport.read_interrupt(timeout)? else {
            return Ok(None);
        };
        Ok(decode_keys(&pkt))
    }

    pub fn read_status(&mut self) -> Result<FullDeviceStatus, HidError> {
        let mode_info = self.read_mode()?;
        let touch_delay = self.read_touch_delay()?;
        let sensitivity = self.read_sensitivity()?.to_vec();
        let light = self.read_light()?;
        Ok(FullDeviceStatus {
            mode_info,
            touch_delay,
            light,
            sensitivity,
        })
    }
}
