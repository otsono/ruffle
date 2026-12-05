//! The math functions behind `Math` in both virtual machines.
//!
//! Flash Player calls the math library of the system it runs on, so its
//! results differ slightly between systems. By default Ruffle does the same,
//! through Rust's standard library.
//!
//! With the `portable_math` feature, these functions are computed by the
//! `libm` crate instead, which gives the same results on every platform. This
//! is what the web build always does, as it has no system library, and it lets
//! the other builds agree with it, and with each other, bit for bit.

macro_rules! math_fn {
    ($name:ident, $std:ident, $portable:ident) => {
        #[inline]
        pub fn $name(x: f64) -> f64 {
            #[cfg(feature = "portable_math")]
            {
                libm::$portable(x)
            }
            #[cfg(not(feature = "portable_math"))]
            {
                x.$std()
            }
        }
    };
}

math_fn!(sin, sin, sin);
math_fn!(cos, cos, cos);
math_fn!(tan, tan, tan);
math_fn!(asin, asin, asin);
math_fn!(acos, acos, acos);
math_fn!(atan, atan, atan);
math_fn!(exp, exp, exp);
math_fn!(ln, ln, log);

#[inline]
pub fn atan2(y: f64, x: f64) -> f64 {
    #[cfg(feature = "portable_math")]
    {
        libm::atan2(y, x)
    }
    #[cfg(not(feature = "portable_math"))]
    {
        y.atan2(x)
    }
}

#[inline]
pub fn powf(base: f64, exponent: f64) -> f64 {
    #[cfg(feature = "portable_math")]
    {
        libm::pow(base, exponent)
    }
    #[cfg(not(feature = "portable_math"))]
    {
        base.powf(exponent)
    }
}
