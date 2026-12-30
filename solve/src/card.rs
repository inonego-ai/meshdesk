//! The graphics card: the whole way to the aim, round by round. The aim, the limits and what counts are the same as in
//! `aim.rs`, which also looks at where the points came to before that counts.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use wgpu::*;

use crate::aim::PARTS;
use crate::limits::{FOLDED, GAP, PUSH, WIDE};
use meshdesk_core::vec3::V3;

/// No point, no line.
pub const NONE: u32 = u32::MAX;
/// How many steps a round takes, and how many more each time what met joins the limits.
const STEPS: usize = 60;
const AGAIN: [usize; 2] = [30, 30];
/// After so many steps what the limits push with is looked at anew.
const FORCES: usize = 10;
/// How often what is still wrong goes back at most: half of its way at first, then all of it.
const BACK: usize = 14;
/// How many steps the card gets at once. In between it can draw the screen.
const AT_ONCE: usize = 15;
/// Which part of the way to where it belongs a point goes in a step.
const PART: f32 = 0.3;
/// How much more than the hold on a point a limit counts that is missed: one of a face, and one between two parts.
const STIFF: f32 = 5.0;
const STIFF_NEAR: f32 = 20.0;
/// How far apart two parts may be to join the limits, as part of how far their points may go.
const FAR: f32 = 0.6;
/// How many pairs of parts near each other there is room for at first.
const ROOM: usize = 400_000;
/// Bytes: how far the numbers of a step are from those of the next one.
const GIVEN: usize = 256;
/// What is known by name, how many lie in one box, and how many are summed at once.
const KNOWN: usize = 262_144;
const BOXED: usize = 32;
const SUMMED: usize = 256;

/// The numbers of `limits.rs` and `aim.rs` that the card goes by.
pub const LIMITS: [f64; 5] = [WIDE, FOLDED, PUSH, GAP, PARTS as f64];

/// How long to wait for a round before the card counts as lost.
const WAIT: Duration = Duration::from_secs(10);

/// The numbers of one step.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct Given {
    on: f32,
    part: f32,
    hold: f32,
    stiff: f32,
    stiff_near: f32,
    gap: f32,
    far: f32,
    /// How many times edges may run through faces of their own piece.
    most: u32,
    points: u32,
    rows: u32,
    faces: u32,
    among: u32,
    met_faces: u32,
    edges: u32,
    met_edges: u32,
    room: u32,
    turned: u32,
}

/// How the place of a point follows from its row.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Seat {
    pub row: i32,
    pub reach: f32,
    pub turn: [f32; 3],
    pub own: u32,
    pub others: u32,
    pub piece: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Face {
    pub points: [u32; 4],
    pub arc: [f32; 4],
    pub cell: [f32; 4],
    pub fold: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Among {
    pub face: u32,
    pub count: u32,
    pub cell: f32,
    pub allowed: f32,
    pub beside: [u32; 4],
    pub held: u32,
    pub free: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Row {
    pub point: u32,
    pub twin: u32,
    pub blocks: [u32; 2],
    pub uses: [u32; 2],
    pub line: [u32; 2],
    pub right: [f32; 4],
    pub shut: [f32; 4],
}

/// The aim and its limits, written out for the card. The rows start from no way at all.
#[derive(Default)]
pub struct Problem {
    pub hold: f32,
    /// Each point, with its cell.
    pub from: Vec<[f32; 4]>,
    pub seat: Vec<Seat>,
    pub face: Vec<Face>,
    pub among: Vec<Among>,
    pub row: Vec<Row>,
    pub blocks: Vec<[f32; 4]>,
    pub uses: Vec<u32>,
    /// Where in `uses` it begins what turns each face.
    pub turned: usize,
    pub line: Vec<[f32; 4]>,
    /// All that can meet: faces, then the two points of each edge, the diagonals of quads last.
    pub can_meet: Vec<u32>,
    pub met_faces: usize,
    pub edges: usize,
}

const NAMES: [&str; 37] = [
    "begin", "place", "remember", "areas", "quads", "quads_dual", "turns", "turns_dual", "turn_faces", "pairs",
    "pairs_dual", "step", "finish", "clear", "boxes", "near_faces", "near_edges", "pair_groups", "sum_some", "sum_all",
    "firsts", "fill", "ordered", "forget", "know", "right", "calm", "through", "judge", "look", "over", "halve", "stay",
    "stay_all", "allow", "settle", "firmer",
];

/// The program for the card, with the numbers that it shares with this one.
fn program() -> String {
    let (wide, folded) = (WIDE.to_radians(), FOLDED.to_radians());
    format!(
        "const NONE = {NONE}u; const KNOWN = {KNOWN}u; const BOXED = {BOXED}u; const SUMMED = {SUMMED}u;\n\
         const WIDE = {wide:?}; const FOLDED = {folded:?}; const PUSH = {PUSH:?};\n{}",
        include_str!("card.wgsl")
    )
}

struct Card {
    name: String,
    device: Device,
    queue: Queue,
    layout: BindGroupLayout,
    programs: Vec<ComputePipeline>,
}

/// What went wrong with the card, if anything did. It is not asked again then.
static TROUBLE: OnceLock<String> = OnceLock::new();

/// The card, opened the first time it is asked for.
fn card() -> Option<&'static Card> {
    static CARD: OnceLock<Option<Card>> = OnceLock::new();
    CARD.get_or_init(open).as_ref().filter(|_| trouble().is_none())
}

fn open() -> Option<Card> {
    let mut wanted = InstanceDescriptor::new_without_display_handle();
    wanted.backends = Backends::VULKAN;
    wanted.flags = InstanceFlags::empty();
    let options = RequestAdapterOptions { power_preference: PowerPreference::HighPerformance, ..Default::default() };
    let adapter = pollster::block_on(Instance::new(wanted).request_adapter(&options)).ok()?;
    // A processor that plays a card is slower than the way for processors.
    if adapter.get_info().device_type == DeviceType::Cpu || adapter.limits().max_storage_buffers_per_shader_stage < 26 {
        return None;
    }
    let limits = DeviceDescriptor { required_limits: adapter.limits(), ..Default::default() };
    let (device, queue) = pollster::block_on(adapter.request_device(&limits)).ok()?;
    device.on_uncaptured_error(Arc::new(|error: Error| drop(TROUBLE.set(error.to_string()))));
    device.set_device_lost_callback(|_, why| drop(TROUBLE.set(why)));
    let text = ShaderSource::Wgsl(program().into());
    let module = device.create_shader_module(ShaderModuleDescriptor { label: None, source: text });
    let entry = |binding: u32| BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        count: None,
        ty: BindingType::Buffer {
            ty: match binding {
                0 => BufferBindingType::Uniform,
                _ => BufferBindingType::Storage { read_only: binding < 10 },
            },
            has_dynamic_offset: binding == 0,
            min_binding_size: None,
        },
    };
    let entries: Vec<BindGroupLayoutEntry> = (0..27).map(entry).collect();
    let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor { label: None, entries: &entries });
    let all = PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&layout)], immediate_size: 0 };
    let all = device.create_pipeline_layout(&all);
    let program = |name: &&str| {
        device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: None,
            layout: Some(&all),
            module: &module,
            entry_point: Some(name),
            compilation_options: Default::default(),
            cache: None,
        })
    };
    let programs = NAMES.iter().map(program).collect();
    Some(Card { name: adapter.get_info().name, device, queue, layout, programs })
}

/// What the card is called, where there is one that goes on.
pub fn name() -> Option<&'static str> {
    card().map(|card| card.name.as_str())
}

/// Why the card did not go on, where it did not.
pub fn trouble() -> Option<&'static str> {
    TROUBLE.get().map(String::as_str)
}

/// Where the points came to in a round.
pub struct Round {
    /// The way of each row.
    pub ways: Vec<V3>,
    /// Which points stay where they are, as something would break otherwise.
    pub stuck: Vec<bool>,
}

/// The way of the points to the aim on the card.
pub struct Way {
    card: &'static Card,
    problem: Problem,
    memory: Memory,
    /// The ways of the rows so far.
    ways: Vec<[f32; 4]>,
}

/// What the card holds of a problem, with room for so many pairs.
struct Memory {
    room: usize,
    given: Buffer,
    group: BindGroup,
    ways: Buffer,
    /// How many pairs there are, after how many each point has.
    count: Buffer,
    wrong: Buffer,
    /// How many groups go through all pairs.
    groups: Buffer,
    /// What is read after a round: the ways, which points stay, and how many pairs there are.
    back: Buffer,
}

/// How many times a program runs: for so many things, so many at once, or for all pairs that were found.
enum Times {
    Of(usize, usize),
    Pairs,
}
use Times::{Of, Pairs};

/// What is written down for the card to do next: programs, with the step whose numbers they take.
struct Todo<'a> {
    card: &'a Card,
    memory: &'a Memory,
    programs: Vec<(usize, &'static str, Times)>,
}

impl Todo<'_> {
    /// Do these one after another, with the numbers of a step.
    fn go<const N: usize>(&mut self, step: usize, programs: [(&'static str, Times); N]) {
        self.programs.extend(programs.map(|(name, times)| (step, name, times)));
    }

    /// Give the card what is written down so far, and then these to copy: from where in which buffer, where to in
    /// another, and how many bytes. It can do something else before what comes next.
    fn submit(&mut self, copies: &[(&Buffer, usize, &Buffer, usize, usize)]) {
        let mut list = self.card.device.create_command_encoder(&Default::default());
        let mut pass = list.begin_compute_pass(&Default::default());
        for (step, name, times) in self.programs.drain(..) {
            let program = NAMES.iter().position(|known| *known == name).expect("a program of the card");
            pass.set_bind_group(0, &self.memory.group, &[(step * GIVEN) as u32]);
            pass.set_pipeline(&self.card.programs[program]);
            match times {
                Of(count, at_once) => pass.dispatch_workgroups(count.div_ceil(at_once) as u32, 1, 1),
                Pairs => pass.dispatch_workgroups_indirect(&self.memory.groups, 0),
            }
        }
        drop(pass);
        for &(from, at, to, there, size) in copies {
            list.copy_buffer_to_buffer(from, at as u64, to, there as u64, Some(size as u64));
        }
        self.card.queue.submit([list.finish()]);
    }
}

impl Way {
    /// From where the aim starts, or nothing where there is no card, or none that has room for all of it.
    pub fn new(problem: Problem) -> Option<Way> {
        let (card, ways) = (card()?, vec![[0.0; 4]; problem.row.len()]);
        Some(Way { card, memory: Memory::new(card, &problem, &ways, ROOM)?, problem, ways })
    }

    /// One round, or nothing where the card did not go on. `own` is how many times edges run through
    /// faces of their own piece now.
    pub fn round(&mut self, own: usize) -> Option<Round> {
        loop {
            let given = self.problem.given(self.memory.room, own);
            self.card.queue.write_buffer(&self.memory.given, 0, &given);
            match self.rounded()? {
                Ok(round) => return trouble().is_none().then_some(round),
                // As much room as is needed now, and some more, as it can get more on the way.
                Err(pairs) => self.memory = Memory::new(self.card, &self.problem, &self.ways, pairs + pairs / 4)?,
            }
        }
    }

    /// Go on from these ways of the rows, where that is not where the last round came to.
    pub fn go_from(&mut self, ways: &[V3]) {
        let ways: Vec<[f32; 4]> = ways.iter().map(|&[x, y, z]| [x as f32, y as f32, z as f32, 0.0]).collect();
        if ways != self.ways {
            self.card.queue.write_buffer(&self.memory.ways, 0, cast_slice(&ways));
            self.ways = ways;
        }
    }

    /// One round, or how many pairs there are where that is more than there is room for.
    fn rounded(&mut self) -> Option<Result<Round, usize>> {
        let Way { card, problem, memory, .. } = &*self;
        let (points, rows, faces) = (problem.from.len(), problem.row.len(), problem.face.len());
        let (amongs, edges, boxes) = (problem.among.len(), problem.edges, problem.boxes());
        let mut todo = Todo { card, memory, programs: Vec::new() };
        let steps = |todo: &mut Todo, count: usize| {
            for step in 0..count {
                let nth = step % FORCES;
                todo.go(nth, [("place", Of(points, 64)), ("areas", Of(faces, 64))]);
                if nth == 0 && step > 0 {
                    todo.go(nth, [("quads_dual", Of(faces, 64)), ("turns_dual", Of(amongs, 64))]);
                    todo.go(nth, [("pairs_dual", Pairs)]);
                }
                todo.go(nth, [("quads", Of(faces, 64)), ("turns", Of(amongs, 64)), ("turn_faces", Of(faces, 64))]);
                todo.go(nth, [("pairs", Pairs), ("step", Of(rows, 64)), ("finish", Of(rows, 64))]);
                if (step + 1) % AT_ONCE == 0 {
                    todo.submit(&[]);
                }
            }
        };
        // What is near what.
        todo.go(0, [("begin", Of(rows, 64)), ("place", Of(points, 64)), ("remember", Of(points, 64))]);
        todo.go(0, [("look", Of(amongs, 64)), ("boxes", Of(boxes, 64)), ("clear", Of(points + 1, 64))]);
        todo.go(0, [("near_faces", Of(points, 16)), ("near_edges", Of(edges, 16)), ("pair_groups", Of(1, 1))]);
        todo.submit(&[(&memory.count, points * 4 + 4, &memory.groups, 0, 12)]);
        let sums = points.div_ceil(SUMMED);
        todo.go(0, [("sum_some", Of(sums, 16)), ("sum_all", Of(1, 1)), ("firsts", Of(sums, 16))]);
        todo.go(0, [("right", Of(points + 2, 64)), ("fill", Pairs), ("ordered", Of(points, 16))]);
        steps(&mut todo, STEPS);
        todo.go(0, [("right", Of(points + 2, 64))]);
        // What met joins the limits, and all goes on from there.
        for more in AGAIN {
            todo.go(0, [("calm", Of(1, 1)), ("settle", Of(rows, 64)), ("place", Of(points, 64))]);
            todo.go(0, [("boxes", Of(boxes, 64)), ("through", Of(edges, 16)), ("firmer", Pairs)]);
            steps(&mut todo, more);
            todo.go(0, [("right", Of(points + 2, 64))]);
        }
        todo.go(0, [("forget", Of(KNOWN, 64)), ("know", Pairs)]);
        // What is still wrong goes back, until nothing is.
        for back in 0..BACK {
            todo.go(0, [("calm", Of(1, 1)), ("settle", Of(rows, 64)), ("place", Of(points, 64))]);
            todo.go(0, [("boxes", Of(boxes, 64)), ("through", Of(edges, 16)), ("over", Of(amongs, 64))]);
            todo.go(0, [("judge", Of(1, 1))]);
            if back + 1 < BACK {
                todo.go(0, [(if back + 1 < PARTS { "halve" } else { "stay" }, Of(rows, 64))]);
            }
        }
        todo.go(0, [("stay_all", Of(rows, 64)), ("allow", Of(1, 1))]);
        let (rows, points) = (rows * 16, points * 4);
        todo.submit(&[
            (&memory.ways, 0, &memory.back, 0, rows),
            (&memory.wrong, 0, &memory.back, rows, points),
            (&memory.count, points, &memory.back, rows + points, 4),
        ]);

        memory.back.map_async(MapMode::Read, .., |_| ());
        let done = card.device.poll(PollType::Wait { submission_index: None, timeout: Some(WAIT) });
        let Some(held) = memory.back.get_mapped_range(..).ok().filter(|_| done.is_ok()) else {
            drop(TROUBLE.set("it took too long".into()));
            return None;
        };
        let numbers: Vec<[u8; 4]> = held[..rows + points + 4].as_chunks().0.to_vec();
        drop(held);
        memory.back.unmap();
        let (ways, marks) = numbers.split_at(rows / 4);
        let pairs = u32::from_ne_bytes(marks[points / 4]) as usize;
        if pairs > memory.room {
            return Some(Err(pairs));
        }
        self.ways = ways.as_chunks().0.iter().map(|way| way.map(f32::from_ne_bytes)).collect();
        let ways = self.ways.iter().map(|way| [0, 1, 2].map(|k| way[k] as f64)).collect();
        Some(Ok(Round { ways, stuck: marks[..points / 4].iter().map(|&mark| u32::from_ne_bytes(mark) == 3).collect() }))
    }
}

impl Problem {
    /// The numbers of each step until the limits are looked at anew.
    fn given(&self, room: usize, own: usize) -> Vec<u8> {
        let mut given = vec![0; GIVEN * FORCES];
        for (step, given) in given.chunks_mut(GIVEN).enumerate() {
            let numbers = Given {
                on: step as f32 / (step as f32 + 3.0),
                part: PART,
                hold: self.hold,
                stiff: STIFF,
                stiff_near: STIFF_NEAR,
                gap: GAP as f32,
                far: FAR,
                most: own as u32,
                points: self.from.len() as u32,
                rows: self.row.len() as u32,
                faces: self.face.len() as u32,
                among: self.among.len() as u32,
                met_faces: self.met_faces as u32,
                edges: self.edges as u32,
                met_edges: self.met_edges() as u32,
                room: room as u32,
                turned: self.turned as u32,
            };
            given[..size_of::<Given>()].copy_from_slice(bytes_of(&numbers));
        }
        given
    }

    fn met_edges(&self) -> usize {
        (self.can_meet.len() - self.met_faces) / 2
    }

    fn boxes(&self) -> usize {
        self.met_faces.div_ceil(BOXED) + self.met_edges().div_ceil(BOXED)
    }
}

impl Memory {
    /// Nothing where the card has no room for that much.
    fn new(card: &Card, problem: &Problem, ways: &[[f32; 4]], room: usize) -> Option<Memory> {
        let Problem { from, seat, face, among, row, blocks, uses, line, can_meet, edges, .. } = problem;
        let (points, rows, faces, amongs) = (from.len(), row.len(), face.len(), among.len());
        let limits = card.device.limits();
        let largest = [blocks.len() * 16, faces * 192 + rows * 16, room * 64].into_iter().max();
        let widest = [points.div_ceil(16), edges.div_ceil(16), room.div_ceil(64)].into_iter().max();
        if largest > Some(limits.max_storage_buffer_binding_size as usize)
            || widest > Some(limits.max_compute_workgroups_per_dimension as usize)
        {
            return None;
        }

        let buffer = |size: usize, usage: BufferUsages| {
            let size = size.max(GIVEN) as u64;
            card.device.create_buffer(&BufferDescriptor { label: None, size, usage, mapped_at_creation: false })
        };
        let filled = |bytes: &[u8], usage: BufferUsages| {
            let buffer = buffer(bytes.len(), usage | BufferUsages::COPY_DST);
            card.queue.write_buffer(&buffer, 0, bytes);
            buffer
        };
        let stored = BufferUsages::STORAGE;
        // Numbers of four bytes each.
        let empty = |count: usize| buffer(count * 4, stored | BufferUsages::COPY_SRC);
        // In the order in which the programs have them.
        let buffers = [
            buffer(GIVEN * FORCES, BufferUsages::UNIFORM | BufferUsages::COPY_DST),
            filled(cast_slice(from), stored),
            filled(cast_slice(seat), stored),
            filled(cast_slice(face), stored),
            filled(cast_slice(among), stored),
            filled(cast_slice(row), stored),
            filled(cast_slice(blocks), stored),
            filled(cast_slice(uses), stored),
            filled(cast_slice(line), stored),
            filled(cast_slice(can_meet), stored),
            filled(cast_slice(ways), stored | BufferUsages::COPY_SRC),
            empty(rows * 4),
            empty(rows * 4),
            empty(points * 4),
            empty(faces * 4),
            empty((faces * 12 + rows) * 4),
            empty((faces * 3 + amongs) * 4),
            empty((amongs * 2 + faces) * 4),
            empty(points + 4),
            empty(room * 16),
            empty(room * 4),
            empty(room * 4),
            empty(KNOWN * 2),
            empty(points + 3),
            empty(points * 4),
            empty(problem.boxes() * 8),
            empty(points + 1 + points.div_ceil(SUMMED)),
        ];
        let entries = buffers.iter().enumerate().map(|(k, buffer)| {
            let size = BufferSize::new(if k == 0 { GIVEN as u64 } else { buffer.size() });
            let resource = BindingResource::Buffer(BufferBinding { buffer, offset: 0, size });
            BindGroupEntry { binding: k as u32, resource }
        });
        let entries: Vec<BindGroupEntry> = entries.collect();
        let group = BindGroupDescriptor { label: None, layout: &card.layout, entries: &entries };
        let [given, ways, count, wrong] = [0, 10, 18, 23].map(|k| buffers[k].clone());
        Some(Memory {
            room,
            given,
            group: card.device.create_bind_group(&group),
            ways,
            count,
            wrong,
            groups: buffer(12, BufferUsages::INDIRECT | BufferUsages::COPY_DST),
            back: buffer((rows * 4 + points + 1) * 4, BufferUsages::MAP_READ | BufferUsages::COPY_DST),
        })
    }
}
