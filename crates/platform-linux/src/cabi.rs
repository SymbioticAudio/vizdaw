//! Declarations of a C library that is opened at run time, and the same
//! declarations as data, so that `tests/ffi_headers.rs` can compare each of
//! them with the installed headers. One macro makes both: nothing can be
//! declared without being checked.
//!
//! The types' names in the data are Rust's, as written in the declarations.
//! A struct's member is compared by its offset and size, not by its type: an
//! `i32` declared as `u32` is not found. Functions and callbacks are compared
//! by their whole signatures.

/// How a number of ours may differ from the installed header's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Equal.
    Same,
    /// Equal or smaller: what we only read, up to the part we declare, and
    /// version numbers.
    AtMost,
    /// Equal, or smaller with a smaller number of this name: a table of
    /// callbacks, which the library reads as far as its version promises.
    AtMostIfOlder(&'static str),
}

/// A function: its name and the Rust types of its result ("": none) and
/// arguments.
#[derive(Debug, Clone, Copy)]
pub struct Function<'a> {
    /// Its name in C.
    pub name: &'a str,
    /// The result's type.
    pub ret: &'a str,
    /// The arguments' types.
    pub args: &'a [&'a str],
}

/// A member of a struct or union.
#[derive(Debug, Clone, Copy)]
pub struct Member {
    /// Its name; a Rust keyword has `r#` before it.
    pub name: &'static str,
    /// Where it begins, in bytes.
    pub offset: usize,
    /// Its size in bytes.
    pub size: usize,
    /// Its type.
    pub ty: &'static str,
}

/// A struct or union that is not a table of functions.
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    /// Its name in C.
    pub name: &'static str,
    /// `AtMost`: only its beginning is declared, and it is only read
    /// through a pointer, never made or copied.
    pub rule: Rule,
    /// Its size in bytes.
    pub size: usize,
    /// Every declared member.
    pub members: &'static [Member],
}

/// A table of functions after a version number: events we hand out, or
/// methods we call.
#[derive(Debug, Clone, Copy)]
pub struct Table {
    /// Its name in C.
    pub name: &'static str,
    /// How its size compares.
    pub rule: Rule,
    /// The name of its version number.
    pub version_name: &'static str,
    /// That number, as we use it.
    pub version: u32,
    /// Its size in bytes.
    pub size: usize,
    /// Each function and where its pointer is, in bytes.
    pub members: &'static [(Function<'static>, usize)],
}

/// A number.
#[derive(Debug, Clone, Copy)]
pub struct Constant {
    /// Its name in C.
    pub name: &'static str,
    /// Our value.
    pub value: i64,
    /// How it compares.
    pub rule: Rule,
}

/// A C enum, declared as a plain integer.
#[derive(Debug, Clone, Copy)]
pub struct Enum {
    /// Its name in C.
    pub name: &'static str,
    /// Its size in bytes.
    pub size: usize,
    /// Whether it has negative values.
    pub signed: bool,
}

/// A text that is a macro in C.
#[derive(Debug, Clone, Copy)]
pub struct Text {
    /// Its name in C.
    pub name: &'static str,
    /// Our value.
    pub value: &'static std::ffi::CStr,
}

/// All that is declared of one library.
#[derive(Debug, Clone, Copy)]
pub struct Interface<'a> {
    /// The exported functions, as loaded.
    pub functions: &'a [Function<'a>],
    /// The structs and unions.
    pub layouts: &'a [Layout],
    /// The tables of events and methods.
    pub tables: &'a [Table],
    /// The numbers.
    pub constants: &'a [Constant],
    /// The enums.
    pub enums: &'a [Enum],
    /// The texts.
    pub texts: &'a [Text],
}

/// `struct Lib`, with a pointer for each function of the library and the
/// library itself, its loader `Lib::symbols`, and `FUNCTIONS`.
macro_rules! functions {
    (
        $(#[$meta:meta])*
        pub struct $lib:ident;
        $(fn $name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)?;)*
    ) => {
        $(#[$meta])*
        pub struct $lib {
            $(pub $name: unsafe extern "C" fn($($arg: $ty),*) $(-> $ret)?,)*
            /// Never closed: its threads and the callbacks it holds may
            /// outlive whoever used it last.
            _library: std::mem::ManuallyDrop<libloading::Library>,
        }

        impl $lib {
            /// Every function of `library`; `None` when one is missing.
            ///
            /// # Safety
            /// The library's functions of these names have these types.
            unsafe fn symbols(library: libloading::Library) -> Option<Self> {
                $(
                    // SAFETY: the caller vouches for the type. `Option` makes
                    // a symbol whose address is null a missing one.
                    let $name = unsafe {
                        library.get::<Option<unsafe extern "C" fn($($ty),*) $(-> $ret)?>>(
                            concat!(stringify!($name), "\0").as_bytes(),
                        )
                    };
                    let $name = (*$name.ok()?)?;
                )*
                Some(Self { $($name,)* _library: std::mem::ManuallyDrop::new(library) })
            }
        }

        const FUNCTIONS: &[$crate::cabi::Function] = &[$($crate::cabi::Function {
            name: stringify!($name),
            ret: concat!($(stringify!($ret))?),
            args: &[$(stringify!($ty)),*],
        }),*];
    };
}

/// The structs and unions, and `LAYOUTS`. Each begins with its `Rule`.
macro_rules! layouts {
    ($(
        $(#[$meta:meta])*
        $rule:ident $kind:tt $name:ident { $($member:ident: $ty:ty),* $(,)? }
    )*) => {
        $(
            $(#[$meta])*
            #[derive(Clone, Copy)]
            pub $kind $name { $(pub $member: $ty),* }
        )*

        const LAYOUTS: &[$crate::cabi::Layout] = &[$($crate::cabi::Layout {
            name: stringify!($name),
            rule: $crate::cabi::Rule::$rule,
            size: size_of::<$name>(),
            members: &[$($crate::cabi::Member {
                name: stringify!($member),
                offset: std::mem::offset_of!($name, $member),
                size: size_of::<$ty>(),
                ty: stringify!($ty),
            }),*],
        }),*];
    };
}

/// The tables of functions, their version numbers, and `TABLES`. `events`
/// are ours, for the library to call; `methods` are the library's, declared
/// as far as we call them.
macro_rules! tables {
    (@rule events $version:ident) => { $crate::cabi::Rule::AtMostIfOlder(stringify!($version)) };
    (@rule methods $version:ident) => { $crate::cabi::Rule::AtMost };
    ($(
        $kind:ident $name:ident, $version:ident = $number:literal {
            $(fn $member:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)?;)*
        }
    )*) => {
        $(
            pub const $version: u32 = $number;

            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct $name {
                pub version: u32,
                $(pub $member: Option<unsafe extern "C" fn($($arg: $ty),*) $(-> $ret)?>,)*
            }

            impl $name {
                /// Our version, and no function.
                pub const EMPTY: Self = Self { version: $version, $($member: None,)* };
            }
        )*

        const TABLES: &[$crate::cabi::Table] = &[$($crate::cabi::Table {
            name: stringify!($name),
            rule: tables!(@rule $kind $version),
            version_name: stringify!($version),
            version: $version,
            size: size_of::<$name>(),
            members: &[$((
                $crate::cabi::Function {
                    name: stringify!($member),
                    ret: concat!($(stringify!($ret))?),
                    args: &[$(stringify!($ty)),*],
                },
                std::mem::offset_of!($name, $member),
            )),*],
        }),*];
    };
}

/// The numbers, and `CONSTANTS`. Each begins with its `Rule`.
macro_rules! constants {
    ($($rule:ident $name:ident: $ty:ty = $value:expr;)*) => {
        $(pub const $name: $ty = $value;)*

        const CONSTANTS: &[$crate::cabi::Constant] = &[$($crate::cabi::Constant {
            name: stringify!($name),
            value: $name as i64,
            rule: $crate::cabi::Rule::$rule,
        }),*];
    };
}

/// The enums as integers, and `ENUMS`.
macro_rules! enums {
    ($($name:ident: $ty:ty;)*) => {
        $(pub type $name = $ty;)*

        const ENUMS: &[$crate::cabi::Enum] = &[$($crate::cabi::Enum {
            name: stringify!($name),
            size: size_of::<$ty>(),
            signed: <$ty>::MIN != 0,
        }),*];
    };
}

/// The texts, and `TEXTS`.
macro_rules! texts {
    ($($name:ident = $value:literal;)*) => {
        $(pub const $name: &std::ffi::CStr = $value;)*

        const TEXTS: &[$crate::cabi::Text] = &[$($crate::cabi::Text {
            name: stringify!($name),
            value: $name,
        }),*];
    };
}

pub(crate) use {constants, enums, functions, layouts, tables, texts};
