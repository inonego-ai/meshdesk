//! A program that stays on with the graphics card open, so that a command does not have to open it, which takes longer
//! than many a calculation. A command reads and writes its folder itself, and hands over only the way of the points,
//! round by round. What comes out is the same as without.
//!
//! Only programs of the same user on the same computer can ask it: it listens to no others, and answers only who knows
//! the first of the two secrets that it wrote down for them when it began. By the second they know that it is the one
//! that answers, and not another program that listens where it did.

use std::fs;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{Read, Result, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use bytemuck::{Pod, bytes_of, cast_slice, cast_slice_mut};

use crate::card::{self, LIMITS, Problem, Round, name, trouble};
use meshdesk_core::vec3::{V3, ZERO};

/// After so long with nothing to do it ends.
const IDLE: Duration = Duration::from_secs(30 * 60);
/// How long a command looks for it, and how long it takes at most to greet one that comes, which it does whatever else
/// it is doing.
const LOOK: Duration = Duration::from_millis(200);
const GREET: Duration = Duration::from_secs(5);
/// How long either waits for the other before it goes on alone.
const WAIT: Duration = Duration::from_secs(60);
/// What both have to agree on: the texts of all that has to do with it, and the limits, as one number.
const BUILD: u64 = told([include_str!("card.rs"), include_str!("card.wgsl"), include_str!("stay.rs")]);

/// What a program asks for.
const FIND: u64 = 0;
const END: u64 = 1;

const fn told(texts: [&str; 3]) -> u64 {
    let (mut sum, mut i) = (0xcbf2_9ce4_8422_2325, 0);
    while i < LIMITS.len() {
        sum = (sum ^ LIMITS[i].to_bits()).wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    i = 0;
    while i < texts.len() {
        let (text, mut k) = (texts[i].as_bytes(), 0);
        while k < text.len() {
            sum = (sum ^ text[k] as u64).wrapping_mul(0x0100_0000_01b3);
            k += 1;
        }
        i += 1;
    }
    sum
}

/// Where it is found: its port, what who asks has to know, and what it answers.
#[derive(Clone, Copy)]
struct Door {
    port: u64,
    secrets: [u64; 2],
}

impl Door {
    fn file() -> Option<PathBuf> {
        Some(std::env::home_dir()?.join(".meshdesk").join("stay"))
    }

    fn read() -> Option<Door> {
        let text = fs::read_to_string(Door::file()?).ok()?;
        let numbers: Option<Vec<u64>> = text.split_whitespace().map(|number| number.parse().ok()).collect();
        let [port, one, two] = numbers?.try_into().ok()?;
        Some(Door { port, secrets: [one, two] })
    }

    /// Write it down for this user alone.
    fn write(&self) -> std::result::Result<(), String> {
        let file = Door::file().ok_or("there is no home folder to say in how to reach it")?;
        let [one, two] = self.secrets;
        let written = || {
            fs::create_dir_all(file.parent().expect("a file in a folder"))?;
            drop(fs::remove_file(&file));
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            write!(options.open(&file)?, "{} {one} {two}", self.port)
        };
        written().map_err(|why| format!("{}: {why}", file.display()))
    }

    /// Take away what is written down, unless it is of another one by now.
    fn remove(&self) {
        if Door::read().is_some_and(|door| door.port == self.port && door.secrets == self.secrets) {
            drop(Door::file().map(fs::remove_file));
        }
    }

    /// Ask for something, and be told the build of the one that stays. Nothing where it is not on.
    fn knock(&self, what: u64) -> Option<(TcpStream, u64)> {
        let place = SocketAddr::from((Ipv4Addr::LOCALHOST, u16::try_from(self.port).ok()?));
        let mut there = TcpStream::connect_timeout(&place, LOOK).ok()?;
        ready(&there, GREET).ok()?;
        there.write_all(cast_slice(&[self.secrets[0], what, BUILD])).ok()?;
        let mut told = [0; 2];
        there.read_exact(cast_slice_mut(&mut told)).ok()?;
        ready(&there, WAIT).ok()?;
        (told[0] == self.secrets[1]).then_some((there, told[1]))
    }

    /// Greet one that knocks: whether it wants the one that stays to end, or nothing where it wants no more.
    fn greet(&self, there: &mut TcpStream) -> Option<bool> {
        ready(there, GREET).ok()?;
        let mut asked = [0; 3];
        there.read_exact(cast_slice_mut(&mut asked)).ok()?;
        let [secret, what, build] = asked;
        if secret != self.secrets[0] {
            return None;
        }
        there.write_all(cast_slice(&[self.secrets[1], BUILD])).ok()?;
        ready(there, WAIT).ok()?;
        (what == END || build == BUILD).then_some(what == END)
    }
}

/// How long to wait for the other at most.
fn ready(there: &TcpStream, wait: Duration) -> Result<()> {
    there.set_nodelay(true)?;
    there.set_read_timeout(Some(wait))?;
    there.set_write_timeout(Some(wait))
}

fn number(there: &mut TcpStream) -> Result<u64> {
    let mut number = [0];
    there.read_exact(cast_slice_mut(&mut number))?;
    Ok(number[0])
}

/// So many of something, with how many there are before them.
fn send<T: Pod>(there: &mut TcpStream, these: &[T]) -> Result<()> {
    there.write_all(bytes_of(&(these.len() as u64)))?;
    there.write_all(cast_slice(these))
}

fn receive<T: Pod>(there: &mut TcpStream) -> Result<Vec<T>> {
    let mut these = vec![T::zeroed(); number(there)? as usize];
    there.read_exact(cast_slice_mut(&mut these))?;
    Ok(these)
}

fn receive_text(there: &mut TcpStream) -> Result<String> {
    Ok(String::from_utf8_lossy(&receive(there)?).into_owned())
}

impl Problem {
    fn send(&self, there: &mut TcpStream) -> Result<()> {
        let numbers = [self.hold.to_bits(), self.turned as u32, self.met_faces as u32, self.edges as u32];
        send(there, &numbers)?;
        send(there, &self.from)?;
        send(there, &self.seat)?;
        send(there, &self.face)?;
        send(there, &self.among)?;
        send(there, &self.row)?;
        send(there, &self.blocks)?;
        send(there, &self.uses)?;
        send(there, &self.line)?;
        send(there, &self.can_meet)
    }

    fn receive(there: &mut TcpStream) -> Result<Problem> {
        let numbers: Vec<u32> = receive(there)?;
        let &[hold, turned, met_faces, edges] = numbers.as_slice() else {
            return Err(std::io::ErrorKind::InvalidData.into());
        };
        // As they were sent, one after another.
        Ok(Problem {
            hold: f32::from_bits(hold),
            turned: turned as usize,
            met_faces: met_faces as usize,
            edges: edges as usize,
            from: receive(there)?,
            seat: receive(there)?,
            face: receive(there)?,
            among: receive(there)?,
            row: receive(there)?,
            blocks: receive(there)?,
            uses: receive(there)?,
            line: receive(there)?,
            can_meet: receive(there)?,
        })
    }
}

/// The way of the points to the aim on the card: that of the program that stays, or else of this one.
pub enum Way {
    There(There),
    Here(Box<card::Way>),
}

/// The way on the card of the program that stays.
pub struct There {
    there: TcpStream,
    name: String,
    /// The ways of the rows to go on from, where that is not where the last round came to.
    ways: Vec<V3>,
    last: Vec<V3>,
}

/// Why the program that stays was of no use, or not to the end, if it is on.
static OTHER: OnceLock<&str> = OnceLock::new();

/// What there is to say about the program that stays, if anything.
pub fn note() -> Option<&'static str> {
    OTHER.get().copied()
}

impl There {
    fn new(problem: &Problem) -> Option<There> {
        // Once is enough to find that out.
        if note().is_some() {
            return None;
        }
        let door = Door::read()?;
        let Some((mut there, build)) = door.knock(FIND) else {
            door.remove();
            return None;
        };
        if build != BUILD {
            let why = "meshdesk stay is on, but of another build, so it was not used. End it with meshdesk stay --end";
            OTHER.get_or_init(|| why);
            return None;
        }
        let Ok(name) = receive_text(&mut there) else {
            OTHER.get_or_init(|| "meshdesk stay had something else to do for too long, so it was not used");
            return None;
        };
        problem.send(&mut there).ok()?;
        let last = vec![ZERO; problem.row.len()];
        (number(&mut there).ok()? == 1).then_some(There { there, name, ways: Vec::new(), last })
    }

    fn round(&mut self, own: usize) -> Result<Round> {
        send(&mut self.there, &[own as u64])?;
        send(&mut self.there, &std::mem::take(&mut self.ways))?;
        let ways: Vec<V3> = receive(&mut self.there)?;
        let stuck: Vec<u8> = receive(&mut self.there)?;
        self.last.clone_from(&ways);
        Ok(Round { ways, stuck: stuck.iter().map(|&stuck| stuck == 1).collect() })
    }
}

impl Way {
    /// From where the aim starts, or nothing where there is no card, or none that has room for all of it.
    pub fn new(problem: Problem) -> Option<Way> {
        match There::new(&problem) {
            Some(there) => Some(Way::There(there)),
            None => Some(Way::Here(Box::new(card::Way::new(problem)?))),
        }
    }

    /// One round, or nothing where the card did not go on. `own` is how many times edges run through faces of their own
    /// piece now.
    pub fn round(&mut self, own: usize) -> Option<Round> {
        match self {
            Way::There(there) => {
                let round = there.round(own).ok();
                if round.is_none() {
                    OTHER.get_or_init(|| "meshdesk stay broke off on the way, so the processor went on from there");
                }
                round
            }
            Way::Here(here) => here.round(own),
        }
    }

    /// Go on from these ways of the rows, where that is not where the last round came to.
    pub fn go_from(&mut self, ways: &[V3]) {
        match self {
            Way::There(there) if there.last != ways => there.ways = ways.to_vec(),
            Way::There(_) => {}
            Way::Here(here) => here.go_from(ways),
        }
    }

    /// What the card is called.
    pub fn name(&self) -> String {
        match self {
            Way::There(there) => format!("{}, kept open by meshdesk stay", there.name),
            Way::Here(_) => name().unwrap_or_default().into(),
        }
    }
}

/// Answer one program, until it has what it wants or is gone.
fn answer(there: &mut TcpStream, card: &str) -> Result<()> {
    send(there, card.as_bytes())?;
    let way = card::Way::new(Problem::receive(there)?);
    there.write_all(bytes_of(&(way.is_some() as u64)))?;
    let Some(mut way) = way else { return Ok(()) };
    // It asks for as many rounds as it needs, and then it is gone.
    while let Ok(own) = receive::<u64>(there) {
        let ways: Vec<V3> = receive(there)?;
        if !ways.is_empty() {
            way.go_from(&ways);
        }
        let Some(Round { ways, stuck }) = way.round(own.first().copied().unwrap_or(0) as usize) else {
            return Ok(());
        };
        send(there, &ways)?;
        send(there, &stuck.iter().map(|&stuck| stuck as u8).collect::<Vec<u8>>())?;
    }
    Ok(())
}

/// Stay on until told to end, or until there was nothing to do for long. `begun` is told what the card is called once
/// others can ask.
pub fn stay(begun: impl FnOnce(&str)) -> std::result::Result<String, String> {
    if Door::read().is_some_and(|door| door.knock(FIND).is_some()) {
        return Err("meshdesk stay is on already; meshdesk stay --end ends it".into());
    }
    let card = name().ok_or_else(|| match trouble() {
        Some(why) => format!("the graphics card did not go on: {why}"),
        None => "there is no graphics card to keep open. Commands do without".into(),
    })?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|why| why.to_string())?;
    let port = listener.local_addr().map_err(|why| why.to_string())?.port();
    let secrets = [0, 0].map(|_| RandomState::new().build_hasher().finish());
    let door = Door { port: port.into(), secrets };
    door.write()?;
    begun(card);
    let (guests, next) = channel();
    std::thread::spawn(move || {
        for mut guest in listener.incoming().flatten() {
            let Some(end) = door.greet(&mut guest) else { continue };
            if guests.send((guest, end)).is_err() {
                break;
            }
        }
    });
    let why = loop {
        match next.recv_timeout(IDLE) {
            Ok((_, true)) => break "told to",
            // One that breaks off is no reason to end.
            Ok((mut guest, false)) => {
                drop(answer(&mut guest, card));
                if let Some(why) = trouble() {
                    break why;
                }
            }
            Err(RecvTimeoutError::Timeout) => break "nothing to do for 30 minutes",
            Err(RecvTimeoutError::Disconnected) => break "nothing can be heard any more",
        }
    };
    door.remove();
    Ok(format!("ended: {why}"))
}

/// End the one that stays on, once it is through with what it does.
pub fn end() -> std::result::Result<String, String> {
    let door = Door::read().ok_or("meshdesk stay is not on")?;
    match door.knock(END) {
        Some(_) => Ok("meshdesk stay ended".into()),
        None => {
            door.remove();
            Err("meshdesk stay is not on".into())
        }
    }
}
