use std::io::{Read, Write};
use rayon::prelude::*;
use sha2::Digest;
#[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
struct Point { x: f64, y: Option<i32>, tags: Vec<String> }
#[derive(clap::Parser, Debug)]
struct Args { #[arg(short, long, default_value_t = 3)] count: u32, name: Option<String> }
fn main() {
    let re = regex::Regex::new(r"(\w+)@(\w+)\.com").unwrap();
    for c in re.captures_iter("mail bob@example.com and eve@test.com, not x@y.org") { println!("{} at {}", &c[1], &c[2]); }
    let p = Point { x: 1.5e-7, y: Some(-3), tags: vec!["a\"b".into(), "ü".into()] };
    let s = serde_json::to_string(&p).unwrap();
    println!("{s} {}", serde_json::from_str::<Point>(&s).unwrap() == p);
    println!("{:?}", serde_json::from_str::<Point>("{\"x\": tru}").unwrap_err().to_string());
    let v: Vec<u64> = (0..100_000u64).into_par_iter().map(|x| x * x % 1000).filter(|x| x % 3 == 0).collect();
    println!("{} {}", v.len(), v.par_iter().sum::<u64>());
    let (tx, rx) = crossbeam::channel::bounded(4);
    crossbeam::scope(|sc| { for i in 0..4 { let tx = tx.clone(); sc.spawn(move |_| for k in 0..100 { tx.send(i * k).unwrap() }); } drop(tx); println!("{}", rx.iter().sum::<i32>()); }).unwrap();
    println!("{:x}", sha2::Sha256::digest(b"hello world"));
    println!("{:x}", sha2::Sha512::digest(vec![7u8; 1000]));
    println!("{:?}", <Args as clap::Parser>::try_parse_from(["x", "--count", "5", "bob"]).unwrap());
    println!("{}", <Args as clap::Parser>::try_parse_from(["x", "--cont"]).unwrap_err());
    let mut f = num_bigint::BigUint::from(1u32); for i in 1..=60u32 { f *= i; } println!("{f} {}", &f / 12345678901234567890u128 % 97u32);
    println!("{}", (chrono::NaiveDate::from_ymd_opt(2024, 2, 28).unwrap() + chrono::Days::new(2)).format("%A %e %B %Y"));
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let hs: Vec<_> = (0..10u64).map(|i| tokio::spawn(async move { tokio::time::sleep(std::time::Duration::from_millis(10 - i)).await; i * i })).collect();
        let mut t = 0; for h in hs { t += h.await.unwrap(); } println!("tokio {t}");
    });
    let data: Vec<u8> = (0..50_000u32).flat_map(|i| (i / 7).to_le_bytes()).collect();
    let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default()); e.write_all(&data).unwrap(); let z = e.finish().unwrap();
    let mut back = vec![]; flate2::read::GzDecoder::new(&z[..]).read_to_end(&mut back).unwrap(); println!("{} {}", z.len(), back == data);
    use rand::{Rng, SeedableRng}; let mut r = rand::rngs::StdRng::seed_from_u64(42); println!("{} {:.6}", r.random_range(0..1000), r.random::<f64>());
    let m: indexmap::IndexMap<_, _> = ["z", "a", "m"].iter().enumerate().map(|(i, k)| (*k, i)).collect(); println!("{m:?}");
    let h: hashbrown::HashMap<u32, u32> = (0..1000).map(|i| (i, i * 2)).collect(); println!("{}", h[&500] + h.len() as u32);
}
