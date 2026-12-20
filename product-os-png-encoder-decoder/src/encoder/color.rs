/// PNG color types as defined in the PNG specification.
///
/// Different color types support different bit depths:
/// - Grayscale: 1, 2, 4, 8, 16 bits
/// - RGB: 8, 16 bits
/// - Palette: 1, 2, 4, 8 bits
/// - Grayscale + Alpha: 8, 16 bits
/// - RGB + Alpha: 8, 16 bits
pub enum ProductOSPNGColorType {
    /// Each pixel is a grayscale sample
    Grayscale,
    /// Each pixel is an R,G,B triple
    RGB,
    /// Each pixel is a palette index; a PLTE chunk must appear
    Palette,
    /// Each pixel is a grayscale sample followed by an alpha sample
    GrayscaleAlpha,
    /// Each pixel is an R,G,B triple followed by an alpha sample
    RGBAlpha,
}

impl ProductOSPNGColorType {
    /// Get the PNG color type value for this color type.
    ///
    /// Returns the numeric value used in the IHDR chunk.
    #[allow(dead_code)] // Will be used by decoder
    pub(crate) fn to_value(&self) -> u8 {
        match self {
            Self::Grayscale => 0,
            Self::RGB => 2,
            Self::Palette => 3,
            Self::GrayscaleAlpha => 4,
            Self::RGBAlpha => 6,
        }
    }

    /// Check if a bit depth is valid for this color type.
    #[allow(dead_code)] // Will be used by decoder
    pub(crate) fn is_valid_bit_depth(&self, depth: u8) -> bool {
        match self {
            Self::Grayscale => matches!(depth, 1 | 2 | 4 | 8 | 16),
            Self::RGB | Self::GrayscaleAlpha | Self::RGBAlpha => matches!(depth, 8 | 16),
            Self::Palette => matches!(depth, 1 | 2 | 4 | 8),
        }
    }

    /// Get the default bit depth for this color type.
    #[allow(dead_code)] // Will be used by decoder
    pub(crate) fn default_bit_depth(&self) -> u8 {
        match self {
            Self::Grayscale => 1,
            Self::RGB | Self::GrayscaleAlpha | Self::RGBAlpha | Self::Palette => 8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_color_type_values() {
        assert_eq!(ProductOSPNGColorType::Grayscale.to_value(), 0);
        assert_eq!(ProductOSPNGColorType::RGB.to_value(), 2);
        assert_eq!(ProductOSPNGColorType::Palette.to_value(), 3);
        assert_eq!(ProductOSPNGColorType::GrayscaleAlpha.to_value(), 4);
        assert_eq!(ProductOSPNGColorType::RGBAlpha.to_value(), 6);
    }

    #[test]
    fn test_valid_bit_depths() {
        assert!(ProductOSPNGColorType::Grayscale.is_valid_bit_depth(1));
        assert!(ProductOSPNGColorType::Grayscale.is_valid_bit_depth(8));
        assert!(!ProductOSPNGColorType::Grayscale.is_valid_bit_depth(7));

        assert!(ProductOSPNGColorType::RGB.is_valid_bit_depth(8));
        assert!(ProductOSPNGColorType::RGB.is_valid_bit_depth(16));
        assert!(!ProductOSPNGColorType::RGB.is_valid_bit_depth(4));
    }
}
