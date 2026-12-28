//! Adds a fixed one-way delay in each direction to a TCP connection, preserving order and pipelining, so a
//! measured round trip to Postgres costs what a real network hop would.
use std::{io::{Read, Write}, net::{TcpListener, TcpStream}, sync::mpsc, thread, time::{Duration, Instant}};
fn pump(mut from: TcpStream, mut to: TcpStream, delay: Duration) {
    let (tx, rx) = mpsc::channel::<(Instant, Vec<u8>)>();
    thread::spawn(move || { for (due, b) in rx { let now = Instant::now(); if due > now { thread::sleep(due - now); } if to.write_all(&b).is_err() { return; } } let _ = to.shutdown(std::net::Shutdown::Write); });
    thread::spawn(move || { let mut b = vec![0u8; 65536]; while let Ok(n) = from.read(&mut b) { if n == 0 || tx.send((Instant::now() + delay, b[..n].to_vec())).is_err() { return; } } });
}
fn main() {
    let a: Vec<String> = std::env::args().collect(); let delay = Duration::from_micros(a[3].parse::<u64>().unwrap() / 2);
    for c in TcpListener::bind(&a[1]).unwrap().incoming().flatten() {
        let u = TcpStream::connect(&a[2]).unwrap(); c.set_nodelay(true).unwrap(); u.set_nodelay(true).unwrap();
        pump(c.try_clone().unwrap(), u.try_clone().unwrap(), delay); pump(u, c, delay);
    }
}
