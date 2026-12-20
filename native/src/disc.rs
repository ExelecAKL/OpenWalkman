//! Read-only Audio CD support. No eject, lock, write or data-track requests.
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};
const SECTOR: usize = 2352;
#[derive(Clone, Debug)]
pub struct Track {
    pub drive: String,
    pub number: u8,
    first: i32,
    end: i32,
}
impl Track {
    pub fn seconds(&self) -> f64 {
        (self.end - self.first) as f64 / 75.
    }
}
fn tracks(drive: &str, toc: &[(u8, bool, i32)]) -> Vec<Track> {
    toc.windows(2)
        .filter(|p| p[0].1 && p[0].2 >= 0 && p[1].2 > p[0].2 && p[1].2 < 500_000)
        .map(|p| Track {
            drive: drive.into(),
            number: p[0].0,
            first: p[0].2,
            end: p[1].2,
        })
        .collect()
}
#[cfg(windows)]
mod reader {
    use super::*;
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn DeviceIoControl(
            h: *mut c_void,
            op: u32,
            input: *const u8,
            size: u32,
            data: *mut u8,
            len: u32,
            n: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
    }
    pub fn drives() -> Vec<String> {
        (b'A'..=b'Z')
            .filter(|&d| unsafe { GetDriveTypeW([d as u16, 58, 92, 0].as_ptr()) == 5 })
            .map(|x| format!("{}:", x as char))
            .collect()
    }
    pub fn open(d: &str) -> io::Result<File> {
        File::open(format!(r"\\.\{}", d))
    }
    fn control(file: &File, op: u32, input: &[u8], out: &mut [u8]) -> io::Result<usize> {
        let mut n = 0;
        // Both buffers and the drive handle live through the synchronous call.
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                op,
                input.as_ptr(),
                input.len() as u32,
                out.as_mut_ptr(),
                out.len() as u32,
                &mut n,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(n as usize)
        }
    }
    pub fn read_toc(f: &File, drive: &str) -> io::Result<Vec<Track>> {
        let mut buf = [0u8; 804];
        let n = control(f, 0x24000, &[], &mut buf)?;
        if n < 20 || n > buf.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut toc = vec![];
        for r in buf[4..n].chunks_exact(8) {
            let sector = (i32::from(r[5]) * 60 + i32::from(r[6])) * 75 + i32::from(r[7]) - 150;
            toc.push((r[2], r[1] & 4 == 0, sector));
            if r[2] == 0xaa {
                break;
            }
        }
        Ok(tracks(drive, &toc))
    }
    pub fn read(f: &File, sector: i32, buf: &mut [u8]) -> io::Result<()> {
        let mut input = [0u8; 16];
        input[..8].copy_from_slice(&(i64::from(sector) * 2048).to_le_bytes());
        input[8..12].copy_from_slice(&((buf.len() / SECTOR) as u32).to_le_bytes());
        input[12] = 2; // TRACK_MODE_TYPE::CDDA
        if control(f, 0x2403e, &input, buf)? != buf.len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }
}
#[cfg(target_os = "linux")]
mod reader {
    use super::*;
    use std::{ffi::c_ulong, os::fd::AsRawFd};
    extern "C" {
        fn ioctl(fd: i32, op: c_ulong, ...) -> i32;
    }
    pub fn drives() -> Vec<String> {
        (0..16)
            .map(|i| format!("/dev/sr{i}"))
            .filter(|s| Path::new(s).exists())
            .collect()
    }
    pub fn open(d: &str) -> io::Result<File> {
        File::open(d)
    }
    fn request<T>(f: &File, op: c_ulong, ptr: &mut T) -> io::Result<()> {
        if unsafe { ioctl(f.as_raw_fd(), op, ptr as *mut T) } < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    pub fn read_toc(f: &File, drive: &str) -> io::Result<Vec<Track>> {
        let mut header = [0u8; 2];
        request(f, 0x5305, &mut header)?;
        let mut toc = vec![];
        for n in (header[0]..=header[1]).chain(std::iter::once(0xaa)) {
            let mut row = [0u8; 12];
            row[0] = n;
            row[2] = 1; // CDROM_LBA
            request(f, 0x5306, &mut row)?;
            toc.push((
                n,
                row[1] & 0x40 == 0,
                i32::from_ne_bytes(row[4..8].try_into().unwrap()),
            ));
        }
        Ok(tracks(drive, &toc))
    }
    pub fn read(f: &File, sector: i32, buf: &mut [u8]) -> io::Result<()> {
        #[repr(C)]
        struct Audio {
            addr: i32,
            format: u8,
            pad: [u8; 3],
            n: i32,
            data: *mut u8,
        }
        request(
            f,
            0x530e,
            &mut Audio {
                addr: sector,
                format: 1,
                pad: [0; 3],
                n: (buf.len() / SECTOR) as i32,
                data: buf.as_mut_ptr(),
            },
        )
    }
}
pub fn scan() -> Result<Vec<Track>, String> {
    let drives = reader::drives();
    if drives.is_empty() {
        return Err("No optical drive detected".into());
    }
    let mut result = vec![];
    let mut reason = "Insert an audio CD, then scan again".to_string();
    for d in drives {
        match reader::open(&d).and_then(|f| reader::read_toc(&f, &d)) {
            Ok(t) => result.extend(t),
            Err(e) => reason = format!("{d}  {e}"),
        }
    }
    if result.is_empty() {
        Err(reason)
    } else {
        Ok(result)
    }
}
fn header(bytes: u32) -> Vec<u8> {
    let mut h = b"RIFF".to_vec();
    h.extend((bytes + 36).to_le_bytes());
    h.extend(b"WAVEfmt ");
    for x in [16u32, 0x20001, 44100, 176400, 0x100004] {
        h.extend(x.to_le_bytes())
    }
    h.extend(b"data");
    h.extend(bytes.to_le_bytes());
    h
}
pub fn import(track: &Track, folder: &Path) -> io::Result<PathBuf> {
    let drive = reader::open(&track.drive)?;
    if !reader::read_toc(&drive, &track.drive)?
        .iter()
        .any(|t| t.first == track.first && t.end == track.end && t.number == track.number)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Disc changed. Scan again.",
        ));
    }
    let folder = folder.join("Discman");
    fs::create_dir_all(&folder)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = folder.join(format!("CD {stamp} - Track {:02}.wav", track.number));
    let tmp = path.with_extension("part");
    let mut out = File::create_new(&tmp)?;
    let work = (|| -> io::Result<()> {
        out.write_all(&header((track.end - track.first) as u32 * SECTOR as u32))?;
        let mut buf = vec![0; SECTOR * 12];
        for sector in (track.first..track.end).step_by(12) {
            let chunk = &mut buf[..((track.end - sector) as usize).min(12) * SECTOR];
            if reader::read(&drive, sector, chunk).is_err() {
                for (i, b) in chunk.chunks_exact_mut(SECTOR).enumerate() {
                    reader::read(&drive, sector + i as i32, b)?;
                }
            }
            out.write_all(chunk)?;
        }
        out.sync_all()
    })();
    drop(out);
    if let Err(e) = work {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(tmp, &path)?;
    Ok(path)
}
#[test]
fn mixed_disc() {
    let t = tracks(
        "test",
        &[
            (1, true, 0),
            (2, false, 750),
            (3, true, 900),
            (170, false, 1050),
        ],
    );
    assert_eq!(t.len(), 2);
    assert_eq!(t[0].seconds(), 10.);
    assert_eq!(header(2352).len(), 44);
    assert_eq!(
        u32::from_le_bytes(header(2352)[24..28].try_into().unwrap()),
        44100
    );
}
