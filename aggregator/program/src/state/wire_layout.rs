//! Compile-time wire layout checks for fixed [`zeropod::ZeroPod`] structs.
//!
//! ZeroPod wire is packed (sum of field `SIZE`s). Rust `#[repr(C)]` with native
//! `u16`/`u32`/`u64` may insert padding, so we do **not** use `offset_of!` or
//! `repr(packed)` (packed breaks the ZeroPod derive via unaligned refs; align-1
//! integer wrappers force `.get()` at every arithmetic call site).
//!
//! Instead each fixed type lists fields in wire order with sizes; we assert
//! `ZeroPod::SIZE == sum` and optionally export cumulative GPA offsets for the
//! JS SDK via [`wire_offsets!`].

/// Assert declared field sizes sum to [`zeropod::ZeroPod::SIZE`].
/// Field order in the macro **must** match the struct / wire order.
#[macro_export]
macro_rules! assert_wire_fields {
   ($ty:ty; $($field:ident : $size:expr),+ $(,)?) => {
      const _: () = {
         let mut total: usize = 0;
         $(total += $size;)+
         assert!(
            match <$ty as zeropod::ZeroPod>::SIZE {
               Some(n) => n,
               None => panic!(concat!(stringify!($ty), " must be fixed-size")),
            } == total
         );
      };
   };
}

/// Like [`assert_wire_fields!`], and defines `$mod` with one `pub const` per
/// field (cumulative packed offset) plus `LEN`.
#[macro_export]
macro_rules! wire_offsets {
   ($mod:ident for $ty:ty { $($field:ident : $size:expr),+ $(,)? }) => {
      #[allow(non_upper_case_globals)]
      pub mod $mod {
         use super::*;
         $crate::wire_offsets!(@build 0usize; $($field : $size),+);
         pub const LEN: usize = {
            let mut n: usize = 0;
            $(n += $size;)+
            n
         };
         const _: () = {
            assert!(
               match <$ty as zeropod::ZeroPod>::SIZE {
                  Some(n) => n,
                  None => panic!(concat!(stringify!($ty), " must be fixed-size")),
               } == LEN
            );
         };
      }
   };
   (@build $off:expr; $field:ident : $size:expr) => {
      pub const $field: usize = $off;
   };
   (@build $off:expr; $field:ident : $size:expr, $($rest:ident : $rs:expr),+) => {
      pub const $field: usize = $off;
      $crate::wire_offsets!(@build $off + $size; $($rest : $rs),+);
   };
}
