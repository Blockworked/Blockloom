//! Read the runtime's loopback preview. Only the newest decoded frame waits for GPUI.
use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender};
use gpui::RenderImage;
use image::{Frame, ImageFormat, ImageReader};
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

pub struct Preview {
    pub pixels: Arc<RenderImage>,
    pub aspect: f32,
    // Retain the interface geometry with the pixels for the design overlay.
    pub _layout: String,
}

pub fn start(port: u16) -> std::io::Result<Receiver<Result<Preview>>> {
    let (send, recv) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("game-preview".into())
        .spawn(move || {
            while !send.is_closed() {
                if let Err(e) = follow(port, &send) {
                    let _ = send.force_send(Err(e));
                }
                std::thread::sleep(Duration::from_millis(400));
            }
        })?;
    Ok(recv)
}

fn follow(port: u16, send: &Sender<Result<Preview>>) -> Result<()> {
    let mut stream =
        TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1))?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.write_all(b"GET /preview.mjpg HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    while !send.is_closed() {
        line.clear();
        match reader.by_ref().take(8192).read_line(&mut line) {
            Ok(0) => anyhow::bail!("Preview disconnected"),
            Ok(_) => ensure!(line.ends_with('\n'), "Invalid preview header"),
            // Paused games can go indefinitely without a new frame.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e.into()),
        }
        if line.trim_end() == "--blockloom-frame" {
            let frame = read_frame(&mut reader)?;
            if send.force_send(Ok(frame)).is_err() {
                break;
            }
        }
    }
    Ok(())
}

fn read_frame(reader: &mut impl BufRead) -> Result<Preview> {
    let mut length = None;
    let mut layout = String::new();
    let mut headers = reader.by_ref().take(1024 * 1024);
    let mut line = String::new();
    loop {
        line.clear();
        headers.read_line(&mut line)?;
        ensure!(line.ends_with('\n'), "Incomplete frame headers");
        if line.trim_end().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                length = Some(value.trim().parse::<usize>()?);
            } else if name.eq_ignore_ascii_case("X-Blockloom-Interface") {
                layout = value.trim().to_owned();
            }
        }
    }
    let length = length.context("Missing frame length")?;
    ensure!(
        (1..=32 * 1024 * 1024).contains(&length),
        "Invalid frame length"
    );
    let mut jpeg = vec![0; length];
    reader.read_exact(&mut jpeg)?;
    let mut decoder = ImageReader::with_format(Cursor::new(jpeg), ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    decoder.limits(limits);
    let mut rgba = decoder.decode()?.into_rgba8();
    let aspect = rgba.width() as f32 / rgba.height() as f32;
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Preview {
        pixels: Arc::new(RenderImage::new(vec![Frame::new(rgba)])),
        aspect,
        _layout: layout,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_is_bounded_before_allocating() {
        for header in [
            "",
            "Content-Length: 0\r\n",
            "Content-Length: 500000000\r\n",
            "Content-Length: 5\r\n",
        ] {
            assert!(read_frame(&mut format!("{header}\r\n").as_bytes()).is_err());
        }
    }

    #[test]
    fn frame_preserves_layout_and_uses_bgra() {
        let mut jpeg = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(
                &[255, 0, 0, 255, 0, 0],
                2,
                1,
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        let mut part = format!(
            "Content-Length: {}\r\nX-Blockloom-Interface: {{\"revision\":4}}\r\n\r\n",
            jpeg.len()
        )
        .into_bytes();
        part.extend(jpeg);
        let f = read_frame(&mut part.as_slice()).unwrap();
        assert_eq!(f.aspect, 2.);
        assert_eq!(f._layout, r#"{"revision":4}"#);
        let bytes = f.pixels.as_bytes(0).unwrap();
        assert!(bytes[0] < 5 && bytes[2] > 250 && bytes[3] == 255);
    }
}
