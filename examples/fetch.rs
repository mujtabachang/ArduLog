//! Lists the logs on a connected vehicle, and downloads the given ids: fetch <folder> [id...]
use ardulog::download::{Command, Update, spawn};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ids: Vec<u16> = args.iter().skip(1).filter_map(|a| a.parse().ok()).collect();
    let w = spawn(|| {});
    w.commands.send(Command::Connect(None)).unwrap();
    let start = std::time::Instant::now();
    for u in w.updates.iter() {
        match u {
            Update::Connected(i) | Update::Info(i) => println!("{:?} {i:?}", start.elapsed()),
            Update::Logs(logs) => {
                logs.iter().for_each(|l| println!("{l:?}"));
                let want: Vec<_> = logs.into_iter().filter(|l| ids.contains(&l.id)).collect();
                if want.is_empty() {
                    w.commands.send(Command::Disconnect).unwrap();
                } else {
                    w.commands.send(Command::Download(want, args[0].clone().into())).unwrap();
                }
            }
            Update::Saved { id, path } => println!("{:?} saved {id} {}", start.elapsed(), path.display()),
            Update::Problem(p) => {
                println!("problem: {p}");
                w.commands.send(Command::Disconnect).unwrap();
            }
            Update::Idle => w.commands.send(Command::Disconnect).unwrap(),
            Update::Disconnected(why) => return println!("disconnected {why:?}"),
            Update::Listing | Update::Progress { .. } | Update::Erasing | Update::Erased => {}
        }
    }
}
