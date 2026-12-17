//! Runs real commands through the shell tool inside the operating system's sandbox, and checks
//! what each one could reach.
#![cfg(target_os = "linux")]

mod both;
mod linux;
mod support;
