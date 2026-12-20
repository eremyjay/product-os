use product_os_http::HeaderMap;

/// A frame of an HTTP body, containing either data or trailers.
pub struct Frame<T> {
    kind: Kind<T>,
}

enum Kind<T> {
    Data(T),
    Trailers(HeaderMap),
}

impl<T> Frame<T> {
    /// Create a DATA frame with the given buffer.
    pub fn data(buf: T) -> Self {
        Self {
            kind: Kind::Data(buf),
        }
    }

    /// Create a TRAILERS frame.
    pub fn trailers(map: HeaderMap) -> Self {
        Self {
            kind: Kind::Trailers(map),
        }
    }

    /// Returns true if this is a DATA frame.
    pub fn is_data(&self) -> bool {
        matches!(self.kind, Kind::Data(_))
    }

    /// Returns true if this is a TRAILERS frame.
    pub fn is_trailers(&self) -> bool {
        matches!(self.kind, Kind::Trailers(_))
    }

    /// Consume self into the DATA payload, if this is a DATA frame.
    pub fn into_data(self) -> Result<T, Self> {
        match self.kind {
            Kind::Data(data) => Ok(data),
            Kind::Trailers(map) => Err(Self {
                kind: Kind::Trailers(map),
            }),
        }
    }

    /// Consume self into the TRAILERS payload, if this is a TRAILERS frame.
    pub fn into_trailers(self) -> Result<HeaderMap, Self> {
        match self.kind {
            Kind::Trailers(map) => Ok(map),
            Kind::Data(data) => Err(Self {
                kind: Kind::Data(data),
            }),
        }
    }

    /// Returns a reference to the DATA payload, if this is a DATA frame.
    pub fn data_ref(&self) -> Option<&T> {
        match &self.kind {
            Kind::Data(data) => Some(data),
            _ => None,
        }
    }

    /// Returns a mutable reference to the DATA payload.
    pub fn data_mut(&mut self) -> Option<&mut T> {
        match &mut self.kind {
            Kind::Data(data) => Some(data),
            _ => None,
        }
    }

    /// Returns a reference to the TRAILERS payload.
    pub fn trailers_ref(&self) -> Option<&HeaderMap> {
        match &self.kind {
            Kind::Trailers(map) => Some(map),
            _ => None,
        }
    }

    /// Returns a mutable reference to the TRAILERS payload.
    pub fn trailers_mut(&mut self) -> Option<&mut HeaderMap> {
        match &mut self.kind {
            Kind::Trailers(map) => Some(map),
            _ => None,
        }
    }

    /// Map the data of this frame.
    pub fn map_data<F, D>(self, f: F) -> Frame<D>
    where
        F: FnOnce(T) -> D,
    {
        match self.kind {
            Kind::Data(data) => Frame {
                kind: Kind::Data(f(data)),
            },
            Kind::Trailers(map) => Frame {
                kind: Kind::Trailers(map),
            },
        }
    }
}

impl<T: core::fmt::Debug> core::fmt::Debug for Frame<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match &self.kind {
            Kind::Data(data) => f.debug_tuple("Data").field(data).finish(),
            Kind::Trailers(map) => f.debug_tuple("Trailers").field(map).finish(),
        }
    }
}
