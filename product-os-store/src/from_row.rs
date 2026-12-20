//! PostgreSQL Row Conversion Utilities
//!
//! This module provides utilities for converting PostgreSQL rows to Rust types,
//! including type mapping between PostgreSQL OIDs and Rust representations.
//!
//! # Overview
//!
//! PostgreSQL uses Object Identifiers (OIDs) to identify data types internally.
//! This module provides:
//!
//! - [`PgType`] enum representing all standard PostgreSQL data types
//! - Conversion utilities from OIDs to type representations
//! - Reference implementations for custom type decoding
//!
//! # PostgreSQL Type System
//!
//! PostgreSQL supports a rich type system including:
//! - Primitive types (bool, integers, floats, text)
//! - Date/time types (date, time, timestamp, interval)
//! - Binary types (bytea)
//! - JSON types (json, jsonb)
//! - Array types (for most base types)
//! - Range types (int4range, tsrange, etc.)
//! - Geometric types (point, line, polygon, etc.)
//! - Network types (inet, cidr, macaddr)
//! - UUID type
//! - Custom/composite types
//!
//! # Example
//!
//! ```ignore
//! use product_os_store::from_row::PgType;
//!
//! // Convert an OID to a PgType
//! let pg_type = PgType::try_from_oid(23); // INT4
//! assert!(matches!(pg_type, Some(PgType::Int4)));
//!
//! // Unknown OIDs return None
//! let unknown = PgType::try_from_oid(99999);
//! assert!(unknown.is_none());
//! ```
//!
//! # References
//!
//! - [PostgreSQL Data Types](https://www.postgresql.org/docs/current/datatype.html)
//! - [PostgreSQL System Catalogs - pg_type](https://www.postgresql.org/docs/current/catalog-pg-type.html)
//! - [sqlx PostgreSQL Types](https://docs.rs/sqlx/latest/sqlx/postgres/types/index.html)

use std::sync::Arc;

/// Stub for custom PostgreSQL types.
///
/// Custom types are user-defined types in PostgreSQL that don't map to
/// standard built-in types. This struct holds metadata about such types.
#[derive(Debug, Clone)]
pub struct PgCustomType {
    /// The OID of the custom type
    pub oid: u32,
    /// The name of the custom type
    pub name: String,
}

/// A string type used for type name declarations.
///
/// This is a simple wrapper around String for type-safe handling of
/// PostgreSQL type names that are declared by name rather than OID.
#[derive(Debug, Clone)]
pub struct UStr(pub String);

/// Represents all PostgreSQL data types supported by this library.
///
/// Each variant corresponds to a PostgreSQL data type, identified by its OID.
/// Array variants represent PostgreSQL array types for the corresponding base type.
///
/// # Type Categories
///
/// ## Boolean
/// - [`Bool`](PgType::Bool) - PostgreSQL `boolean`
///
/// ## Numeric Types
/// - [`Int2`](PgType::Int2) - PostgreSQL `smallint` (2 bytes)
/// - [`Int4`](PgType::Int4) - PostgreSQL `integer` (4 bytes)
/// - [`Int8`](PgType::Int8) - PostgreSQL `bigint` (8 bytes)
/// - [`Float4`](PgType::Float4) - PostgreSQL `real` (4 bytes)
/// - [`Float8`](PgType::Float8) - PostgreSQL `double precision` (8 bytes)
/// - [`Numeric`](PgType::Numeric) - PostgreSQL `numeric`/`decimal`
/// - [`Money`](PgType::Money) - PostgreSQL `money`
///
/// ## Character Types
/// - [`Char`](PgType::Char) - PostgreSQL `"char"` (single byte)
/// - [`Bpchar`](PgType::Bpchar) - PostgreSQL `character(n)`
/// - [`Varchar`](PgType::Varchar) - PostgreSQL `character varying(n)`
/// - [`Text`](PgType::Text) - PostgreSQL `text`
/// - [`Name`](PgType::Name) - PostgreSQL `name` (internal type)
///
/// ## Binary Types
/// - [`Bytea`](PgType::Bytea) - PostgreSQL `bytea`
///
/// ## Date/Time Types
/// - [`Date`](PgType::Date) - PostgreSQL `date`
/// - [`Time`](PgType::Time) - PostgreSQL `time without time zone`
/// - [`Timetz`](PgType::Timetz) - PostgreSQL `time with time zone`
/// - [`Timestamp`](PgType::Timestamp) - PostgreSQL `timestamp without time zone`
/// - [`Timestamptz`](PgType::Timestamptz) - PostgreSQL `timestamp with time zone`
/// - [`Interval`](PgType::Interval) - PostgreSQL `interval`
///
/// ## JSON Types
/// - [`Json`](PgType::Json) - PostgreSQL `json`
/// - [`Jsonb`](PgType::Jsonb) - PostgreSQL `jsonb`
/// - [`Jsonpath`](PgType::Jsonpath) - PostgreSQL `jsonpath`
///
/// ## Geometric Types
/// - [`Point`](PgType::Point) - PostgreSQL `point`
/// - [`Line`](PgType::Line) - PostgreSQL `line`
/// - [`Lseg`](PgType::Lseg) - PostgreSQL `lseg`
/// - [`Box`](PgType::Box) - PostgreSQL `box`
/// - [`Path`](PgType::Path) - PostgreSQL `path`
/// - [`Polygon`](PgType::Polygon) - PostgreSQL `polygon`
/// - [`Circle`](PgType::Circle) - PostgreSQL `circle`
///
/// ## Network Types
/// - [`Inet`](PgType::Inet) - PostgreSQL `inet`
/// - [`Cidr`](PgType::Cidr) - PostgreSQL `cidr`
/// - [`Macaddr`](PgType::Macaddr) - PostgreSQL `macaddr`
/// - [`Macaddr8`](PgType::Macaddr8) - PostgreSQL `macaddr8`
///
/// ## Bit String Types
/// - [`Bit`](PgType::Bit) - PostgreSQL `bit(n)`
/// - [`Varbit`](PgType::Varbit) - PostgreSQL `bit varying(n)`
///
/// ## UUID
/// - [`Uuid`](PgType::Uuid) - PostgreSQL `uuid`
///
/// ## Range Types
/// - [`Int4Range`](PgType::Int4Range) - PostgreSQL `int4range`
/// - [`Int8Range`](PgType::Int8Range) - PostgreSQL `int8range`
/// - [`NumRange`](PgType::NumRange) - PostgreSQL `numrange`
/// - [`TsRange`](PgType::TsRange) - PostgreSQL `tsrange`
/// - [`TstzRange`](PgType::TstzRange) - PostgreSQL `tstzrange`
/// - [`DateRange`](PgType::DateRange) - PostgreSQL `daterange`
///
/// ## Special Types
/// - [`Oid`](PgType::Oid) - PostgreSQL `oid` (object identifier)
/// - [`Void`](PgType::Void) - PostgreSQL `void` (pseudo-type)
/// - [`Unknown`](PgType::Unknown) - PostgreSQL `unknown`
/// - [`Record`](PgType::Record) - PostgreSQL `record` (composite)
/// - [`Custom`](PgType::Custom) - User-defined types
/// - [`DeclareWithName`](PgType::DeclareWithName) - Type declared by name
/// - [`DeclareWithOid`](PgType::DeclareWithOid) - Type declared by OID
#[derive(Debug, Clone)]
pub enum PgType {
    // Boolean
    /// PostgreSQL `boolean` type (OID 16)
    Bool,

    // Binary
    /// PostgreSQL `bytea` type for binary data (OID 17)
    Bytea,

    // Character types
    /// PostgreSQL `"char"` single-byte internal type (OID 18)
    Char,
    /// PostgreSQL `name` internal type for identifiers (OID 19)
    Name,
    /// PostgreSQL `character(n)` fixed-length type (OID 1042)
    Bpchar,
    /// PostgreSQL `character varying(n)` variable-length type (OID 1043)
    Varchar,
    /// PostgreSQL `text` unlimited length type (OID 25)
    Text,

    // Numeric types
    /// PostgreSQL `smallint` 2-byte integer (OID 21)
    Int2,
    /// PostgreSQL `integer` 4-byte integer (OID 23)
    Int4,
    /// PostgreSQL `bigint` 8-byte integer (OID 20)
    Int8,
    /// PostgreSQL `real` 4-byte floating point (OID 700)
    Float4,
    /// PostgreSQL `double precision` 8-byte floating point (OID 701)
    Float8,
    /// PostgreSQL `numeric` arbitrary precision (OID 1700)
    Numeric,
    /// PostgreSQL `money` currency type (OID 790)
    Money,

    // Object identifier
    /// PostgreSQL `oid` object identifier (OID 26)
    Oid,

    // JSON types
    /// PostgreSQL `json` text JSON storage (OID 114)
    Json,
    /// PostgreSQL `json[]` array type (OID 199)
    JsonArray,
    /// PostgreSQL `jsonb` binary JSON storage (OID 3802)
    Jsonb,
    /// PostgreSQL `jsonb[]` array type (OID 3807)
    JsonbArray,
    /// PostgreSQL `jsonpath` JSON path expressions (OID 4072)
    Jsonpath,
    /// PostgreSQL `jsonpath[]` array type (OID 4073)
    JsonpathArray,

    // Geometric types
    /// PostgreSQL `point` geometric point (OID 600)
    Point,
    /// PostgreSQL `point[]` array type (OID 1017)
    PointArray,
    /// PostgreSQL `lseg` line segment (OID 601)
    Lseg,
    /// PostgreSQL `lseg[]` array type (OID 1018)
    LsegArray,
    /// PostgreSQL `path` geometric path (OID 602)
    Path,
    /// PostgreSQL `path[]` array type (OID 1019)
    PathArray,
    /// PostgreSQL `box` rectangular box (OID 603)
    Box,
    /// PostgreSQL `box[]` array type (OID 1020)
    BoxArray,
    /// PostgreSQL `polygon` closed geometric shape (OID 604)
    Polygon,
    /// PostgreSQL `polygon[]` array type (OID 1027)
    PolygonArray,
    /// PostgreSQL `line` infinite line (OID 628)
    Line,
    /// PostgreSQL `line[]` array type (OID 629)
    LineArray,
    /// PostgreSQL `circle` geometric circle (OID 718)
    Circle,
    /// PostgreSQL `circle[]` array type (OID 719)
    CircleArray,

    // Network types
    /// PostgreSQL `cidr` network address (OID 650)
    Cidr,
    /// PostgreSQL `cidr[]` array type (OID 651)
    CidrArray,
    /// PostgreSQL `inet` IP address (OID 869)
    Inet,
    /// PostgreSQL `inet[]` array type (OID 1041)
    InetArray,
    /// PostgreSQL `macaddr` MAC address (OID 829)
    Macaddr,
    /// PostgreSQL `macaddr[]` array type (OID 1040)
    MacaddrArray,
    /// PostgreSQL `macaddr8` EUI-64 MAC address (OID 774)
    Macaddr8,
    /// PostgreSQL `macaddr8[]` array type (OID 775)
    Macaddr8Array,

    // Date/Time types
    /// PostgreSQL `date` calendar date (OID 1082)
    Date,
    /// PostgreSQL `date[]` array type (OID 1182)
    DateArray,
    /// PostgreSQL `time` time without timezone (OID 1083)
    Time,
    /// PostgreSQL `time[]` array type (OID 1183)
    TimeArray,
    /// PostgreSQL `timetz` time with timezone (OID 1266)
    Timetz,
    /// PostgreSQL `timetz[]` array type (OID 1270)
    TimetzArray,
    /// PostgreSQL `timestamp` without timezone (OID 1114)
    Timestamp,
    /// PostgreSQL `timestamp[]` array type (OID 1115)
    TimestampArray,
    /// PostgreSQL `timestamptz` with timezone (OID 1184)
    Timestamptz,
    /// PostgreSQL `timestamptz[]` array type (OID 1185)
    TimestamptzArray,
    /// PostgreSQL `interval` time span (OID 1186)
    Interval,
    /// PostgreSQL `interval[]` array type (OID 1187)
    IntervalArray,

    // Bit string types
    /// PostgreSQL `bit(n)` fixed-length bit string (OID 1560)
    Bit,
    /// PostgreSQL `bit[]` array type (OID 1561)
    BitArray,
    /// PostgreSQL `bit varying(n)` variable-length bit string (OID 1562)
    Varbit,
    /// PostgreSQL `varbit[]` array type (OID 1563)
    VarbitArray,

    // UUID
    /// PostgreSQL `uuid` universally unique identifier (OID 2950)
    Uuid,
    /// PostgreSQL `uuid[]` array type (OID 2951)
    UuidArray,

    // Range types
    /// PostgreSQL `int4range` integer range (OID 3904)
    Int4Range,
    /// PostgreSQL `int4range[]` array type (OID 3905)
    Int4RangeArray,
    /// PostgreSQL `int8range` bigint range (OID 3926)
    Int8Range,
    /// PostgreSQL `int8range[]` array type (OID 3927)
    Int8RangeArray,
    /// PostgreSQL `numrange` numeric range (OID 3906)
    NumRange,
    /// PostgreSQL `numrange[]` array type (OID 3907)
    NumRangeArray,
    /// PostgreSQL `tsrange` timestamp range (OID 3908)
    TsRange,
    /// PostgreSQL `tsrange[]` array type (OID 3909)
    TsRangeArray,
    /// PostgreSQL `tstzrange` timestamptz range (OID 3910)
    TstzRange,
    /// PostgreSQL `tstzrange[]` array type (OID 3911)
    TstzRangeArray,
    /// PostgreSQL `daterange` date range (OID 3912)
    DateRange,
    /// PostgreSQL `daterange[]` array type (OID 3913)
    DateRangeArray,

    // Primitive array types
    /// PostgreSQL `boolean[]` array type (OID 1000)
    BoolArray,
    /// PostgreSQL `bytea[]` array type (OID 1001)
    ByteaArray,
    /// PostgreSQL `"char"[]` array type (OID 1002)
    CharArray,
    /// PostgreSQL `name[]` array type (OID 1003)
    NameArray,
    /// PostgreSQL `smallint[]` array type (OID 1005)
    Int2Array,
    /// PostgreSQL `integer[]` array type (OID 1007)
    Int4Array,
    /// PostgreSQL `bigint[]` array type (OID 1016)
    Int8Array,
    /// PostgreSQL `real[]` array type (OID 1021)
    Float4Array,
    /// PostgreSQL `double precision[]` array type (OID 1022)
    Float8Array,
    /// PostgreSQL `numeric[]` array type (OID 1231)
    NumericArray,
    /// PostgreSQL `money[]` array type (OID 791)
    MoneyArray,
    /// PostgreSQL `text[]` array type (OID 1009)
    TextArray,
    /// PostgreSQL `character(n)[]` array type (OID 1014)
    BpcharArray,
    /// PostgreSQL `character varying(n)[]` array type (OID 1015)
    VarcharArray,
    /// PostgreSQL `oid[]` array type (OID 1028)
    OidArray,

    // Composite/Record types
    /// PostgreSQL `record` pseudo-type for anonymous composite (OID 2249)
    Record,
    /// PostgreSQL `record[]` array type (OID 2287)
    RecordArray,

    // Pseudo-types
    /// PostgreSQL `unknown` type (OID 705)
    Unknown,
    /// PostgreSQL `void` pseudo-type for functions returning nothing (OID 2278)
    ///
    /// See: <https://www.postgresql.org/docs/9.3/datatype-pseudo.html>
    Void,

    // User-defined types
    /// A realized user-defined type.
    ///
    /// When a connection sees a `DeclareWithName` or `DeclareWithOid` variant,
    /// it resolves into this variant before passing it along to `accepts` or
    /// inside of `Value` objects.
    Custom(Arc<PgCustomType>),

    /// Type declared by name, from [`PgTypeInfo::with_name`].
    ///
    /// This is used when the type is known by name but hasn't been resolved
    /// to its actual type information yet.
    DeclareWithName(UStr),

    /// Type declared by OID.
    ///
    /// This is used when the type is known by OID but hasn't been resolved
    /// to its actual type information yet.
    ///
    /// NOTE: Type declaration by ID is notoriously fragile as OIDs can vary
    /// between PostgreSQL installations for user-defined types.
    DeclareWithOid(u32),
}

impl PgType {
    /// Attempts to convert a PostgreSQL OID to its corresponding [`PgType`].
    ///
    /// Maps standard PostgreSQL type OIDs to their corresponding
    /// `PgType` variants. Custom types and types not in this mapping will
    /// return `None`.
    ///
    /// # Arguments
    ///
    /// * `oid` - The PostgreSQL Object Identifier for the type
    ///
    /// # Returns
    ///
    /// * `Some(PgType)` - The corresponding type if the OID is recognized
    /// * `None` - If the OID doesn't match any known type
    ///
    /// # Example
    ///
    /// ```ignore
    /// use product_os_store::from_row::PgType;
    ///
    /// // Standard types
    /// assert!(matches!(PgType::try_from_oid(16), Some(PgType::Bool)));
    /// assert!(matches!(PgType::try_from_oid(23), Some(PgType::Int4)));
    /// assert!(matches!(PgType::try_from_oid(25), Some(PgType::Text)));
    ///
    /// // Unknown OID
    /// assert!(PgType::try_from_oid(99999).is_none());
    /// ```
    ///
    /// # OID Reference
    ///
    /// Common OIDs:
    /// - 16: bool
    /// - 21: int2 (smallint)
    /// - 23: int4 (integer)
    /// - 20: int8 (bigint)
    /// - 25: text
    /// - 1043: varchar
    /// - 1114: timestamp
    /// - 3802: jsonb
    /// - 2950: uuid
    pub fn try_from_oid(oid: u32) -> Option<Self> {
        Some(match oid {
            16 => PgType::Bool,
            17 => PgType::Bytea,
            18 => PgType::Char,
            19 => PgType::Name,
            20 => PgType::Int8,
            21 => PgType::Int2,
            23 => PgType::Int4,
            25 => PgType::Text,
            26 => PgType::Oid,
            114 => PgType::Json,
            199 => PgType::JsonArray,
            600 => PgType::Point,
            601 => PgType::Lseg,
            602 => PgType::Path,
            603 => PgType::Box,
            604 => PgType::Polygon,
            628 => PgType::Line,
            629 => PgType::LineArray,
            650 => PgType::Cidr,
            651 => PgType::CidrArray,
            700 => PgType::Float4,
            701 => PgType::Float8,
            705 => PgType::Unknown,
            718 => PgType::Circle,
            719 => PgType::CircleArray,
            774 => PgType::Macaddr8,
            775 => PgType::Macaddr8Array,
            790 => PgType::Money,
            791 => PgType::MoneyArray,
            829 => PgType::Macaddr,
            869 => PgType::Inet,
            1000 => PgType::BoolArray,
            1001 => PgType::ByteaArray,
            1002 => PgType::CharArray,
            1003 => PgType::NameArray,
            1005 => PgType::Int2Array,
            1007 => PgType::Int4Array,
            1009 => PgType::TextArray,
            1014 => PgType::BpcharArray,
            1015 => PgType::VarcharArray,
            1016 => PgType::Int8Array,
            1017 => PgType::PointArray,
            1018 => PgType::LsegArray,
            1019 => PgType::PathArray,
            1020 => PgType::BoxArray,
            1021 => PgType::Float4Array,
            1022 => PgType::Float8Array,
            1027 => PgType::PolygonArray,
            1028 => PgType::OidArray,
            1040 => PgType::MacaddrArray,
            1041 => PgType::InetArray,
            1042 => PgType::Bpchar,
            1043 => PgType::Varchar,
            1082 => PgType::Date,
            1083 => PgType::Time,
            1114 => PgType::Timestamp,
            1115 => PgType::TimestampArray,
            1182 => PgType::DateArray,
            1183 => PgType::TimeArray,
            1184 => PgType::Timestamptz,
            1185 => PgType::TimestamptzArray,
            1186 => PgType::Interval,
            1187 => PgType::IntervalArray,
            1231 => PgType::NumericArray,
            1266 => PgType::Timetz,
            1270 => PgType::TimetzArray,
            1560 => PgType::Bit,
            1561 => PgType::BitArray,
            1562 => PgType::Varbit,
            1563 => PgType::VarbitArray,
            1700 => PgType::Numeric,
            2278 => PgType::Void,
            2249 => PgType::Record,
            2287 => PgType::RecordArray,
            2950 => PgType::Uuid,
            2951 => PgType::UuidArray,
            3802 => PgType::Jsonb,
            3807 => PgType::JsonbArray,
            3904 => PgType::Int4Range,
            3905 => PgType::Int4RangeArray,
            3906 => PgType::NumRange,
            3907 => PgType::NumRangeArray,
            3908 => PgType::TsRange,
            3909 => PgType::TsRangeArray,
            3910 => PgType::TstzRange,
            3911 => PgType::TstzRangeArray,
            3912 => PgType::DateRange,
            3913 => PgType::DateRangeArray,
            3926 => PgType::Int8Range,
            3927 => PgType::Int8RangeArray,
            4072 => PgType::Jsonpath,
            4073 => PgType::JsonpathArray,
            _ => return None,
        })
    }

    /// Returns the PostgreSQL OID for this type, if known.
    ///
    /// # Returns
    ///
    /// * `Some(u32)` - The OID for standard types
    /// * `None` - For custom types or declared types without resolved OIDs
    ///
    /// # Example
    ///
    /// ```ignore
    /// use product_os_store::from_row::PgType;
    ///
    /// assert_eq!(PgType::Bool.oid(), Some(16));
    /// assert_eq!(PgType::Int4.oid(), Some(23));
    /// assert_eq!(PgType::Text.oid(), Some(25));
    /// ```
    pub fn oid(&self) -> Option<u32> {
        Some(match self {
            PgType::Bool => 16,
            PgType::Bytea => 17,
            PgType::Char => 18,
            PgType::Name => 19,
            PgType::Int8 => 20,
            PgType::Int2 => 21,
            PgType::Int4 => 23,
            PgType::Text => 25,
            PgType::Oid => 26,
            PgType::Json => 114,
            PgType::JsonArray => 199,
            PgType::Point => 600,
            PgType::Lseg => 601,
            PgType::Path => 602,
            PgType::Box => 603,
            PgType::Polygon => 604,
            PgType::Line => 628,
            PgType::LineArray => 629,
            PgType::Cidr => 650,
            PgType::CidrArray => 651,
            PgType::Float4 => 700,
            PgType::Float8 => 701,
            PgType::Unknown => 705,
            PgType::Circle => 718,
            PgType::CircleArray => 719,
            PgType::Macaddr8 => 774,
            PgType::Macaddr8Array => 775,
            PgType::Money => 790,
            PgType::MoneyArray => 791,
            PgType::Macaddr => 829,
            PgType::Inet => 869,
            PgType::BoolArray => 1000,
            PgType::ByteaArray => 1001,
            PgType::CharArray => 1002,
            PgType::NameArray => 1003,
            PgType::Int2Array => 1005,
            PgType::Int4Array => 1007,
            PgType::TextArray => 1009,
            PgType::BpcharArray => 1014,
            PgType::VarcharArray => 1015,
            PgType::Int8Array => 1016,
            PgType::PointArray => 1017,
            PgType::LsegArray => 1018,
            PgType::PathArray => 1019,
            PgType::BoxArray => 1020,
            PgType::Float4Array => 1021,
            PgType::Float8Array => 1022,
            PgType::PolygonArray => 1027,
            PgType::OidArray => 1028,
            PgType::MacaddrArray => 1040,
            PgType::InetArray => 1041,
            PgType::Bpchar => 1042,
            PgType::Varchar => 1043,
            PgType::Date => 1082,
            PgType::Time => 1083,
            PgType::Timestamp => 1114,
            PgType::TimestampArray => 1115,
            PgType::DateArray => 1182,
            PgType::TimeArray => 1183,
            PgType::Timestamptz => 1184,
            PgType::TimestamptzArray => 1185,
            PgType::Interval => 1186,
            PgType::IntervalArray => 1187,
            PgType::NumericArray => 1231,
            PgType::Timetz => 1266,
            PgType::TimetzArray => 1270,
            PgType::Bit => 1560,
            PgType::BitArray => 1561,
            PgType::Varbit => 1562,
            PgType::VarbitArray => 1563,
            PgType::Numeric => 1700,
            PgType::Void => 2278,
            PgType::Record => 2249,
            PgType::RecordArray => 2287,
            PgType::Uuid => 2950,
            PgType::UuidArray => 2951,
            PgType::Jsonb => 3802,
            PgType::JsonbArray => 3807,
            PgType::Int4Range => 3904,
            PgType::Int4RangeArray => 3905,
            PgType::NumRange => 3906,
            PgType::NumRangeArray => 3907,
            PgType::TsRange => 3908,
            PgType::TsRangeArray => 3909,
            PgType::TstzRange => 3910,
            PgType::TstzRangeArray => 3911,
            PgType::DateRange => 3912,
            PgType::DateRangeArray => 3913,
            PgType::Int8Range => 3926,
            PgType::Int8RangeArray => 3927,
            PgType::Jsonpath => 4072,
            PgType::JsonpathArray => 4073,
            PgType::Custom(custom) => return Some(custom.oid),
            PgType::DeclareWithOid(oid) => return Some(*oid),
            PgType::DeclareWithName(_) => return None,
        })
    }

    /// Returns the PostgreSQL type name as a string.
    ///
    /// # Example
    ///
    /// ```ignore
    /// use product_os_store::from_row::PgType;
    ///
    /// assert_eq!(PgType::Bool.name(), "BOOL");
    /// assert_eq!(PgType::Int4.name(), "INT4");
    /// assert_eq!(PgType::Jsonb.name(), "JSONB");
    /// ```
    pub fn name(&self) -> &'static str {
        match self {
            PgType::Bool => "BOOL",
            PgType::Bytea => "BYTEA",
            PgType::Char => "CHAR",
            PgType::Name => "NAME",
            PgType::Int8 => "INT8",
            PgType::Int2 => "INT2",
            PgType::Int4 => "INT4",
            PgType::Text => "TEXT",
            PgType::Oid => "OID",
            PgType::Json => "JSON",
            PgType::JsonArray => "JSONARRAY",
            PgType::Jsonb => "JSONB",
            PgType::JsonbArray => "JSONBARRAY",
            PgType::Jsonpath => "JSONPATH",
            PgType::JsonpathArray => "JSONPATHARRAY",
            PgType::Point => "POINT",
            PgType::PointArray => "POINTARRAY",
            PgType::Lseg => "LSEG",
            PgType::LsegArray => "LSEGARRAY",
            PgType::Path => "PATH",
            PgType::PathArray => "PATHARRAY",
            PgType::Box => "BOX",
            PgType::BoxArray => "BOXARRAY",
            PgType::Polygon => "POLYGON",
            PgType::PolygonArray => "POLYGONARRAY",
            PgType::Line => "LINE",
            PgType::LineArray => "LINEARRAY",
            PgType::Circle => "CIRCLE",
            PgType::CircleArray => "CIRCLEARRAY",
            PgType::Cidr => "CIDR",
            PgType::CidrArray => "CIDRARRAY",
            PgType::Inet => "INET",
            PgType::InetArray => "INETARRAY",
            PgType::Macaddr => "MACADDR",
            PgType::MacaddrArray => "MACADDRARRAY",
            PgType::Macaddr8 => "MACADDR8",
            PgType::Macaddr8Array => "MACADDR8ARRAY",
            PgType::Float4 => "FLOAT4",
            PgType::Float8 => "FLOAT8",
            PgType::Unknown => "UNKNOWN",
            PgType::Date => "DATE",
            PgType::DateArray => "DATEARRAY",
            PgType::Time => "TIME",
            PgType::TimeArray => "TIMEARRAY",
            PgType::Timetz => "TIMETZ",
            PgType::TimetzArray => "TIMETZARRAY",
            PgType::Timestamp => "TIMESTAMP",
            PgType::TimestampArray => "TIMESTAMPARRAY",
            PgType::Timestamptz => "TIMESTAMPTZ",
            PgType::TimestamptzArray => "TIMESTAMPTZARRAY",
            PgType::Interval => "INTERVAL",
            PgType::IntervalArray => "INTERVALARRAY",
            PgType::Bit => "BIT",
            PgType::BitArray => "BITARRAY",
            PgType::Varbit => "VARBIT",
            PgType::VarbitArray => "VARBITARRAY",
            PgType::Numeric => "NUMERIC",
            PgType::NumericArray => "NUMERICARRAY",
            PgType::Money => "MONEY",
            PgType::MoneyArray => "MONEYARRAY",
            PgType::Uuid => "UUID",
            PgType::UuidArray => "UUIDARRAY",
            PgType::Bpchar => "BPCHAR",
            PgType::BpcharArray => "BPCHARARRAY",
            PgType::Varchar => "VARCHAR",
            PgType::VarcharArray => "VARCHARARRAY",
            PgType::BoolArray => "BOOLARRAY",
            PgType::ByteaArray => "BYTEAARRAY",
            PgType::CharArray => "CHARARRAY",
            PgType::NameArray => "NAMEARRAY",
            PgType::Int2Array => "INT2ARRAY",
            PgType::Int4Array => "INT4ARRAY",
            PgType::Int8Array => "INT8ARRAY",
            PgType::Float4Array => "FLOAT4ARRAY",
            PgType::Float8Array => "FLOAT8ARRAY",
            PgType::TextArray => "TEXTARRAY",
            PgType::OidArray => "OIDARRAY",
            PgType::Record => "RECORD",
            PgType::RecordArray => "RECORDARRAY",
            PgType::Void => "VOID",
            PgType::Int4Range => "INT4RANGE",
            PgType::Int4RangeArray => "INT4RANGEARRAY",
            PgType::Int8Range => "INT8RANGE",
            PgType::Int8RangeArray => "INT8RANGEARRAY",
            PgType::NumRange => "NUMRANGE",
            PgType::NumRangeArray => "NUMRANGEARRAY",
            PgType::TsRange => "TSRANGE",
            PgType::TsRangeArray => "TSRANGEARRAY",
            PgType::TstzRange => "TSTZRANGE",
            PgType::TstzRangeArray => "TSTZRANGEARRAY",
            PgType::DateRange => "DATERANGE",
            PgType::DateRangeArray => "DATERANGEARRAY",
            PgType::Custom(_) => "CUSTOM",
            PgType::DeclareWithName(_) => "DECLAREWITHNAME",
            PgType::DeclareWithOid(_) => "DECLAREWITHOID",
        }
    }
}

#[cfg(test)]
#[allow(deprecated)]
mod tests {
    use super::*;

    #[test]
    fn test_try_from_oid_basic_types() {
        assert!(matches!(PgType::try_from_oid(16), Some(PgType::Bool)));
        assert!(matches!(PgType::try_from_oid(23), Some(PgType::Int4)));
        assert!(matches!(PgType::try_from_oid(25), Some(PgType::Text)));
        assert!(matches!(PgType::try_from_oid(3802), Some(PgType::Jsonb)));
        assert!(matches!(PgType::try_from_oid(2950), Some(PgType::Uuid)));
    }

    #[test]
    fn test_try_from_oid_unknown() {
        assert!(PgType::try_from_oid(99999).is_none());
        assert!(PgType::try_from_oid(0).is_none());
    }

    #[test]
    fn test_oid_roundtrip() {
        let test_cases = [
            (16, PgType::Bool),
            (23, PgType::Int4),
            (25, PgType::Text),
            (1114, PgType::Timestamp),
            (3802, PgType::Jsonb),
        ];

        for (expected_oid, pg_type) in test_cases {
            assert_eq!(pg_type.oid(), Some(expected_oid));
            assert!(matches!(PgType::try_from_oid(expected_oid), Some(_)));
        }
    }

    #[test]
    fn test_type_names() {
        assert_eq!(PgType::Bool.name(), "BOOL");
        assert_eq!(PgType::Int4.name(), "INT4");
        assert_eq!(PgType::Text.name(), "TEXT");
        assert_eq!(PgType::Jsonb.name(), "JSONB");
        assert_eq!(PgType::Uuid.name(), "UUID");
    }
}
