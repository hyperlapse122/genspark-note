use super::wire::MAX_PACKET;
use crate::{ImportResult, NoteError as E, Recording, Session};
use crc32fast::Hasher;
use note_audio::{OggOpusWriter, StoredFormat};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub(super) struct Store<'a> {
    session: &'a Session,
    directory: PathBuf,
    _lock: File,
}

impl<'a> Store<'a> {
    pub(super) fn open(session: &'a Session) -> Result<Self, E> {
        let directory = session.directory()?.join("imports");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .recursive(true)
            .create(&directory)
            .map_err(|_| E::Io)?;
        sync_directory(directory.parent().ok_or(E::Io)?)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join("storage.lock"))
            .map_err(|_| E::Io)?;
        lock.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => E::Busy,
            TryLockError::Error(_) => E::Io,
        })?;
        Ok(Self {
            session,
            directory,
            _lock: lock,
        })
    }

    fn paths(&self, file: &Recording) -> Result<Paths, E> {
        let fingerprint = serde_json::to_vec(file).map_err(|_| E::Io)?;
        let stem = self
            .directory
            .join(format!("{:x}", Sha256::digest(fingerprint)));
        Ok(Paths {
            partial: stem.with_extension("raw.partial"),
            checkpoint: stem.with_extension("checkpoint"),
            raw: stem.with_extension("raw"),
            ogg: stem.with_extension("opus"),
        })
    }

    pub(super) fn verified_copy(&self, file: &Recording) -> Result<bool, E> {
        let paths = self.paths(file)?;
        let Some(crc) = file.crc else {
            return Ok(false);
        };
        let mut raw = match File::open(&paths.raw) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(_) => return Err(E::Io),
        };
        if raw.metadata().map_err(|_| E::Io)?.len() != file.size {
            return Ok(false);
        }
        Ok(hash_prefix(self.session, &mut raw, file.size)?.finalize() == crc)
    }

    pub(super) fn existing(&self, file: &Recording) -> Result<Option<ImportResult>, E> {
        if !self.verified_copy(file)? {
            return Ok(None);
        }
        self.paths(file)?.result(file).map(Some)
    }

    pub(super) fn begin(&self, file: Recording) -> Result<Import, E> {
        let paths = self.paths(&file)?;
        let mut raw = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&paths.partial)
            .map_err(|_| E::Io)?;
        let actual = raw.metadata().map_err(|_| E::Io)?.len();
        let mut offset = 0;
        let mut hash = Hasher::new();
        if file.crc.is_some() {
            if let Some((bytes, crc)) = checkpoint(&paths.checkpoint)? {
                if bytes <= file.size && bytes <= actual {
                    let saved = hash_prefix(self.session, &mut raw, bytes)?;
                    if saved.clone().finalize() == crc {
                        offset = bytes;
                        hash = saved;
                    }
                }
            }
        }
        // A packet may have reached the file before its checkpoint became durable.
        if actual != offset {
            raw.set_len(offset).map_err(|_| E::Io)?;
            raw.sync_all().map_err(|_| E::Io)?;
        }
        Ok(Import {
            paths,
            raw,
            file,
            offset,
            hash,
        })
    }
}

struct Paths {
    partial: PathBuf,
    checkpoint: PathBuf,
    raw: PathBuf,
    ogg: PathBuf,
}

impl Paths {
    fn result(&self, file: &Recording) -> Result<ImportResult, E> {
        let verified = file.crc.is_some();
        let ogg_path = if verified && create_ogg(&self.raw, &self.ogg)? {
            Some(path_string(&self.ogg)?)
        } else {
            None
        };
        Ok(ImportResult {
            raw_path: path_string(&self.raw)?,
            ogg_path,
            size: file.size,
            verified,
            restore_failed: false,
        })
    }
}

pub(super) struct Import {
    paths: Paths,
    raw: File,
    file: Recording,
    offset: u64,
    hash: Hasher,
}

impl Import {
    pub(super) fn size(&self) -> u64 {
        self.file.size
    }

    pub(super) fn offset(&self) -> u64 {
        self.offset
    }

    pub(super) fn accept(&mut self, session: &Session, start: u64, data: &[u8]) -> Result<(), E> {
        session.check_cancelled()?;
        let end = start.checked_add(data.len() as u64).ok_or(E::Corrupt)?;
        if start > self.offset || end > self.file.size || data.len() as u64 > MAX_PACKET {
            return Err(E::Corrupt);
        }
        let overlap = (self.offset - start).min(data.len() as u64) as usize;
        if overlap > 0 {
            let mut existing = vec![0; overlap];
            self.raw.seek(SeekFrom::Start(start)).map_err(|_| E::Io)?;
            self.raw.read_exact(&mut existing).map_err(|_| E::Io)?;
            if existing != data[..overlap] {
                remove_if_exists(&self.paths.checkpoint)?;
                return Err(E::Corrupt);
            }
        }
        let new = &data[overlap..];
        if new.is_empty() {
            return Ok(());
        }

        self.raw
            .seek(SeekFrom::Start(self.offset))
            .map_err(|_| E::Io)?;
        self.raw.write_all(new).map_err(|_| E::Io)?;
        self.raw.sync_all().map_err(|_| E::Io)?;
        self.hash.update(new);
        if self.file.crc.is_some() {
            write_checkpoint(&self.paths.checkpoint, end, self.hash.clone().finalize())?;
        }
        self.offset = end;
        session.progress(end);
        Ok(())
    }

    pub(super) fn finish(self) -> Result<ImportResult, E> {
        if self.offset != self.file.size {
            return Err(E::Corrupt);
        }
        if self.file.crc.is_some_and(|crc| self.hash.finalize() != crc) {
            remove_if_exists(&self.paths.checkpoint)?;
            return Err(E::Corrupt);
        }
        drop(self.raw);
        publish(&self.paths.partial, &self.paths.raw)?;
        remove_if_exists(&self.paths.checkpoint)?;
        self.paths.result(&self.file)
    }
}

fn path_string(path: &Path) -> Result<String, E> {
    path.to_str().map(str::to_owned).ok_or(E::Io)
}

fn hash_prefix(session: &Session, file: &mut File, mut count: u64) -> Result<Hasher, E> {
    let mut hash = Hasher::new();
    let mut buffer = [0; 64 * 1024];
    file.seek(SeekFrom::Start(0)).map_err(|_| E::Io)?;
    while count > 0 {
        session.check_cancelled()?;
        let chunk = count.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..chunk]).map_err(|_| E::Io)?;
        hash.update(&buffer[..chunk]);
        count -= chunk as u64;
    }
    Ok(hash)
}

fn checkpoint(path: &Path) -> Result<Option<(u64, u32)>, E> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(E::Io),
    };
    if file.metadata().map_err(|_| E::Io)?.len() != 12 {
        return Ok(None);
    }
    let mut bytes = [0; 8];
    let mut crc = [0; 4];
    file.read_exact(&mut bytes).map_err(|_| E::Io)?;
    file.read_exact(&mut crc).map_err(|_| E::Io)?;
    Ok(Some((u64::from_le_bytes(bytes), u32::from_le_bytes(crc))))
}

fn write_checkpoint(path: &Path, offset: u64, crc: u32) -> Result<(), E> {
    let tmp = path.with_extension("checkpoint.tmp");
    let mut file = File::create(&tmp).map_err(|_| E::Io)?;
    file.write_all(&offset.to_le_bytes()).map_err(|_| E::Io)?;
    file.write_all(&crc.to_le_bytes()).map_err(|_| E::Io)?;
    file.sync_all().map_err(|_| E::Io)?;
    drop(file);
    publish(&tmp, path)
}

fn publish(tmp: &Path, destination: &Path) -> Result<(), E> {
    fs::rename(tmp, destination).map_err(|_| E::Io)?;
    sync_directory(destination.parent().ok_or(E::Io)?)
}

fn sync_directory(directory: &Path) -> Result<(), E> {
    #[cfg(unix)]
    File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(|_| E::Io)?;
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

fn remove_if_exists(path: &Path) -> Result<(), E> {
    match fs::remove_file(path) {
        Ok(()) => sync_directory(path.parent().ok_or(E::Io)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(E::Io),
    }
}

fn create_ogg(raw: &Path, ogg: &Path) -> Result<bool, E> {
    let mut input = BufReader::new(File::open(raw).map_err(|_| E::Io)?);
    let mut bytes = [0; 80];
    input.read_exact(&mut bytes[..1]).map_err(|_| E::Io)?;
    let format = if bytes[0] & 4 == 0 {
        StoredFormat::Mono
    } else {
        StoredFormat::Stereo
    };
    let width = format.packet_bytes();
    input.seek(SeekFrom::Start(0)).map_err(|_| E::Io)?;

    let tmp = ogg.with_extension("opus.partial");
    let file = File::create(&tmp).map_err(|_| E::Io)?;
    let mut writer =
        OggOpusWriter::new(BufWriter::new(file), format.channels(), 32_000).map_err(|_| E::Io)?;
    let mut remaining = input.get_ref().metadata().map_err(|_| E::Io)?.len();
    while remaining > 0 {
        let packet = &mut bytes[..width];
        if remaining < width as u64 {
            drop(writer);
            remove_if_exists(&tmp)?;
            return Ok(false);
        }
        input.read_exact(packet).map_err(|_| E::Io)?;
        if note_audio::stored_format(packet) != Ok(format) {
            drop(writer);
            remove_if_exists(&tmp)?;
            return Ok(false);
        }
        writer.append(packet).map_err(|_| E::Io)?;
        remaining -= width as u64;
    }

    let file = writer
        .finish()
        .map_err(|_| E::Io)?
        .into_inner()
        .map_err(|_| E::Io)?;
    file.sync_all().map_err(|_| E::Io)?;
    drop(file);
    publish(&tmp, ogg)?;
    Ok(true)
}
