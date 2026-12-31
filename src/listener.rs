use crate::Remote;
#[cfg(windows)]
use std::os::windows::io::{AsSocket, BorrowedSocket};
#[cfg(unix)]
use std::{
    fs,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::{
            fs::FileTypeExt,
            net::{UnixDatagram, UnixListener},
        },
    },
    path::Path,
};
use std::{
    io,
    net::{self, SocketAddr, ToSocketAddrs},
};

/// Where a server gets its connections from.
pub(crate) enum Listener {
    Tcp(net::TcpListener),
    #[cfg(unix)]
    Unix(UnixListener),
}

impl Listener {
    pub fn bind(address: impl ToSocketAddrs) -> io::Result<Self> {
        net::TcpListener::bind(address).map(Self::Tcp)
    }

    /// Listens at a path. It replaces a socket that no program uses, but no other file.
    #[cfg(unix)]
    pub fn bind_unix(path: &Path) -> io::Result<Self> {
        if path.as_os_str().is_empty() {
            // Linux would choose an address without a file, to which every user can connect.
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the path is empty",
            ));
        }
        let result = match UnixListener::bind(path) {
            Err(error) if error.kind() == io::ErrorKind::AddrInUse && is_unused_socket(path) => {
                fs::remove_file(path)?;
                UnixListener::bind(path)
            }
            result => result,
        };
        result.map(Self::Unix)
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        match self {
            Self::Tcp(listener) => listener.local_addr(),
            #[cfg(unix)]
            Self::Unix(_) => Err(io::ErrorKind::Unsupported.into()),
        }
    }

    pub fn set_nonblocking(&self) -> io::Result<()> {
        match self {
            Self::Tcp(listener) => listener.set_nonblocking(true),
            #[cfg(unix)]
            Self::Unix(listener) => listener.set_nonblocking(true),
        }
    }

    pub fn accept(&self) -> io::Result<(net::TcpStream, Remote)> {
        match self {
            Self::Tcp(listener) => {
                let (stream, address) = listener.accept()?;
                // Small writes go out at once. It fails only if the connection is already gone.
                let _ = stream.set_nodelay(true);
                Ok((stream, Remote::Tcp(address)))
            }
            // To read, to write and to close are the same system calls for both kinds. So the rest of the
            // server needs only one type.
            #[cfg(unix)]
            Self::Unix(listener) => {
                let stream = OwnedFd::from(listener.accept()?.0).into();
                Ok((stream, Remote::Unix))
            }
        }
    }
}

#[cfg(unix)]
impl AsFd for Listener {
    fn as_fd(&self) -> BorrowedFd<'_> {
        match self {
            Self::Tcp(listener) => listener.as_fd(),
            Self::Unix(listener) => listener.as_fd(),
        }
    }
}

#[cfg(windows)]
impl AsSocket for Listener {
    fn as_socket(&self) -> BorrowedSocket<'_> {
        match self {
            Self::Tcp(listener) => listener.as_socket(),
        }
    }
}

/// Returns whether a program has left its socket behind.
#[cfg(unix)]
fn is_unused_socket(path: &Path) -> bool {
    // It does not follow a symbolic link, because the server would remove only the link.
    let is_socket = fs::symlink_metadata(path).is_ok_and(|data| data.file_type().is_socket());
    // A datagram socket cannot connect to a listener, and the error shows whether there is one. Unlike a
    // connection, this does not wait, and the other program does not notice it.
    let connect = || UnixDatagram::unbound()?.connect(path);
    is_socket && connect().is_err_and(|error| error.kind() == io::ErrorKind::ConnectionRefused)
}
