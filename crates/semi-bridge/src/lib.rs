//! The only door between Rust and C++. Converts types and stops panics; holds no logic.

#[cxx::bridge(namespace = "semi")]
mod ffi {
    extern "Rust" {
        fn core_version() -> String;
    }
}

fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}
