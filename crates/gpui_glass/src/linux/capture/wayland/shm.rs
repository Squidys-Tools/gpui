//! The buffer the compositor writes the screen into: a memory file shared as a `wl_shm` pool,
//! read back with `pread` so no mapping is needed.

use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_shm::{Format, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::{Dispatch, QueueHandle};

use crate::linux::Error;

pub(crate) struct Buffer {
    file: File,
    pool: WlShmPool,
    pub(crate) buffer: WlBuffer,
    size: usize,
}

impl Buffer {
    pub(crate) fn new<D>(
        shm: &WlShm,
        format: Format,
        (width, height, stride): (u32, u32, u32),
        qh: &QueueHandle<D>,
    ) -> Result<Self, Error>
    where
        D: Dispatch<WlShmPool, ()> + Dispatch<WlBuffer, ()> + 'static,
    {
        let size = stride as usize * height as usize;
        let to_error = |what: &str, e: &dyn std::fmt::Display| {
            Error::Capture(format!("shared memory for the screen read: {what}: {e}"))
        };
        let file = File::from(
            memfd_create(c"gpui-glass", MemfdFlags::CLOEXEC)
                .map_err(|e| to_error("memfd_create", &e))?,
        );
        file.set_len(size as u64)
            .map_err(|e| to_error("set_len", &e))?;
        let pool = shm.create_pool(file.as_fd(), size as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            format,
            qh,
            (),
        );
        Ok(Self {
            file,
            pool,
            buffer,
            size,
        })
    }

    /// What the compositor has written so far.
    pub(super) fn read(&self) -> Result<Vec<u8>, Error> {
        let mut bytes = vec![0; self.size];
        self.file
            .read_exact_at(&mut bytes, 0)
            .map_err(|e| Error::Capture(format!("reading the shared screen buffer: {e}")))?;
        Ok(bytes)
    }

    /// Fill `bytes` with what is `offset` bytes in.
    pub(crate) fn read_at(&self, bytes: &mut [u8], offset: u64) -> std::io::Result<()> {
        self.file.read_exact_at(bytes, offset)
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}
