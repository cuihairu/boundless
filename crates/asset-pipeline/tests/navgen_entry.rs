//! BW-13-02-05: the NavGen entry regression. The editor cache's
//! `NavmeshProcessor` entry must drive BW-10's navigation generation —
//! the real `WaypointFlood` plus the real `WaypointGenerator` — and
//! produce the same per-girth record stream the standalone ring
//! (`waypoint_gen::navmesh_processor::process_in_background`) writes.
//!
//! The scene is the slope fixture the waypoint-gen ring tests use:
//! three horizontal slabs at 0.0/1.5/3.0 over `x in [0,10)`, flooded at
//! 0.5 resolution with girths 0.5 and 0.8. Both faces run the identical
//! flood arm (`flood_chunk`), so the entry's blob must equal the ring's
//! byte for byte.

use asset_pipeline::navmesh_processor::{
    ChunkProcessorManagerFace, FloodController, FloodSnapshot, LockedChunks, NavgenChunkFace,
    NavmeshEntityPositions, NavmeshProcessor,
};
use foundation::math::matrix::Matrix;
use foundation::math::vector::Vector3;
use waypoint_gen::flood::{FloodChunk, FloodPhysics, WaypointFlood};
use waypoint_gen::generator::GenChunk;
use waypoint_gen::navmesh_processor::{Girth, GirthPhysicsSource, GirthSection, flood_chunk};
use waypoint_gen::workflow::{DropPhysics, NavmeshProbe};

// ---------------------------------------------------------------------------
// The slope scene: synthetic physics over horizontal slabs, mirroring the
// seam contract of `tools/common/physics_handler.cpp` (the fixture the
// waypoint-gen ring tests use).
// ---------------------------------------------------------------------------

/// A horizontal surface: `x` in `[x0,x1)`, `z` in `[z0,z1)`, at `height`.
struct Slab(f32, f32, f32, f32, f32);

fn slope_slabs() -> Vec<Slab> {
    vec![
        Slab(0.0, 0.0, 3.0, 10.0, 0.0),
        Slab(3.0, 0.0, 7.0, 10.0, 1.5),
        Slab(7.0, 0.0, 10.0, 10.0, 3.0),
    ]
}

/// The per-girth handler the reference builds (`PhysicsHandler(space,
/// girth)`); its girth is the spec's dimensions.
struct ScenePhysics {
    slabs: Vec<Slab>,
    max_step: f32,
    girth_dims: Vector3,
}

impl ScenePhysics {
    fn top_at(&self, x: f32, z: f32, below: f32) -> Option<f32> {
        self.slabs
            .iter()
            .filter(|s| x >= s.0 && x < s.2 && z >= s.1 && z < s.3 && s.4 <= below)
            .map(|s| s.4)
            .fold(None, |best: Option<f32>, h| {
                Some(best.map_or(h, |b: f32| b.max(h)))
            })
    }
}

impl FloodPhysics for ScenePhysics {
    fn get_girth(&self) -> Vector3 {
        self.girth_dims
    }

    fn get_scramble_height(&self) -> f32 {
        0.5
    }

    fn find_drop_point(&mut self, pos: &Vector3, y: &mut f32) -> bool {
        match self.top_at(pos.x, pos.z, pos.y) {
            Some(h) => {
                *y = h;
                true
            }
            None => false,
        }
    }

    fn adjust_move(&mut self, src: &Vector3, dst: &Vector3, dst2: &mut Vector3) {
        match self.top_at(dst.x, dst.z, dst.y + self.get_scramble_height()) {
            Some(h) if (h - src.y).abs() <= self.max_step => {
                *dst2 = Vector3::new(dst.x, h, dst.z);
            }
            _ => {
                *dst2 = Vector3::new(dst.x, -10000.0, dst.z);
            }
        }
    }
}

/// `Girth::from_section` with the ring tests' spec shape: width/depth
/// follow the girth value, height 1.5, defaults for slope and climb.
fn girth(value: f32) -> Girth {
    Girth::from_section(&GirthSection {
        value,
        width: value,
        height: 1.5,
        depth: value,
        max_slope: None,
        max_climb: None,
        always: false,
    })
}

fn girth_dims(value: f32) -> Vector3 {
    Vector3::new(value, 1.5, value)
}

const CHUNK_BB: (Vector3, Vector3) = (Vector3::new(0.0, 0.0, 0.0), Vector3::new(10.0, 4.0, 10.0));

/// The seed the flood starts from and the entity point the set
/// membership floods from — the ring tests' fixture values.
fn centre_seed() -> Vector3 {
    Vector3::new(0.5, 0.5, 0.5)
}

fn entity_point() -> Vector3 {
    Vector3::new(5.0, 2.0, 5.0)
}

// ---------------------------------------------------------------------------
// The chunk face: one outside chunk, navgen's identity grid mapping.
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct OutsideChunk;

impl NavmeshProbe for OutsideChunk {
    fn local_bounds(&self) -> (Vector3, Vector3) {
        CHUNK_BB
    }

    fn transform(&self) -> Matrix {
        Matrix::identity()
    }

    fn transform_inverse(&self) -> Matrix {
        Matrix::identity()
    }

    fn owns(&self, _point: Vector3) -> bool {
        true
    }
}

impl NavgenChunkFace for OutsideChunk {
    fn identifier(&self) -> &str {
        "slope"
    }

    fn is_outside_chunk(&self) -> bool {
        true
    }

    fn loaded(&self) -> bool {
        true
    }

    fn loading(&self) -> bool {
        false
    }

    fn portal_planes(&self) -> Vec<foundation::math::plane::PlaneEq> {
        Vec::new()
    }
}

impl NavmeshEntityPositions for OutsideChunk {
    fn entity_positions(&self) -> Vec<Vector3> {
        vec![entity_point()]
    }
}

/// The `FloodChunk` face the flood arm walks (same one chunk, navgen's
/// identity mapping puts the chunk's coordinates in world space).
impl FloodChunk for OutsideChunk {
    fn owns(&self, _point: &Vector3) -> bool {
        true
    }

    fn min_coord_x(&self) -> f32 {
        -100.0
    }

    fn max_coord_x(&self) -> f32 {
        100.0
    }

    fn min_coord_z(&self) -> f32 {
        -100.0
    }

    fn max_coord_z(&self) -> f32 {
        100.0
    }
}

impl GenChunk for OutsideChunk {
    fn owns(&self, _point: &Vector3) -> bool {
        true
    }

    fn local_bb(&self) -> (Vector3, Vector3) {
        CHUNK_BB
    }
}

// ---------------------------------------------------------------------------
// The real flood controller: one `WaypointFlood` driven through BW-10's
// flood arm, one per-girth physics handler rebuilt per girth.
// ---------------------------------------------------------------------------

struct RealFlood {
    flood: WaypointFlood,
    physics: ScenePhysics,
}

impl RealFlood {
    fn new() -> Self {
        Self {
            flood: WaypointFlood::default(),
            physics: ScenePhysics {
                slabs: slope_slabs(),
                max_step: 0.6,
                girth_dims: girth_dims(0.5),
            },
        }
    }
}

impl DropPhysics for RealFlood {
    fn drop_point(&mut self, point: Vector3) -> Option<f32> {
        let mut y = 0.0;
        self.physics.find_drop_point(&point, &mut y).then_some(y)
    }
}

impl FloodController for RealFlood {
    fn flood(&mut self, girth: f32, entity_points: &[Vector3]) -> bool {
        // `PhysicsHandler(space, girth)` per girth
        // (`chunk_flooder.cpp:283`).
        self.physics.girth_dims = girth_dims(girth);
        flood_chunk(
            &mut self.flood,
            (&CHUNK_BB.0, &CHUNK_BB.1),
            &OutsideChunk,
            &mut self.physics,
            &[centre_seed()],
            entity_points,
            None,
            &|| false,
            0,
        )
    }

    fn stage(&self) -> FloodSnapshot {
        FloodSnapshot::from_stage(&self.flood)
    }
}

// ---------------------------------------------------------------------------
// The manager face: one outside chunk on a one-cell grid, always ready.
// ---------------------------------------------------------------------------

struct EntryManager {
    locks: LockedChunks,
}

impl EntryManager {
    fn new() -> Self {
        Self {
            locks: LockedChunks::default(),
        }
    }
}

impl ChunkProcessorManagerFace for EntryManager {
    fn num_running_threads(&self) -> usize {
        0
    }

    fn add_background_task(&mut self, _processor: u64) {}

    fn add_main_thread_task(&mut self, _processor: u64) {}

    fn locked_chunks(&mut self) -> &mut LockedChunks {
        &mut self.locks
    }

    fn grid_from_chunk_name(&self, _name: &str) -> Option<(i16, i16)> {
        Some((0, 0))
    }

    fn outside_chunk_identifier(&self, x: i32, z: i32) -> String {
        if (x, z) == (0, 0) {
            "slope".to_string()
        } else {
            String::new()
        }
    }

    fn is_outside_chunk(&self, chunk: &String) -> bool {
        chunk == "slope"
    }

    fn chunk_bounds(&self, _chunk: &String) -> (Vector3, Vector3) {
        CHUNK_BB
    }

    fn overlappers(&self, _chunk: &String) -> Vec<String> {
        Vec::new()
    }

    fn outside_neighbours(&self, _chunk: &String) -> Vec<String> {
        Vec::new()
    }

    fn update_chunk_dirty_status(&mut self, _chunk: &String) {}

    fn is_chunk_ready_to_process(&self, _chunk: &String, _ex: i32, _ez: i32) -> bool {
        true
    }

    fn load_chunk_for_processing(&mut self, _chunk: &String, _ex: i32, _ez: i32) -> bool {
        true
    }

    fn spread_invalidate(
        &mut self,
        _chunk: &String,
        _ex: i32,
        _ez: i32,
        _cache_index: usize,
        _changed_item: Option<&str>,
    ) {
    }
}

// ---------------------------------------------------------------------------
// The standalone ring run over the identical scene: the BW-10 face the
// entry's blob must equal.
// ---------------------------------------------------------------------------

/// The per-girth source: one scene handler whose girth dims follow the
/// requested spec, like `PhysicsHandler(space, girth)`.
struct PerGirthPhysics {
    physics: ScenePhysics,
}

impl GirthPhysicsSource for PerGirthPhysics {
    fn physics_for(&mut self, g: &Girth) -> &mut dyn FloodPhysics {
        self.physics.girth_dims = Vector3::new(g.width, g.height, g.depth);
        &mut self.physics
    }
}

/// One standalone ring run over the slope scene for the given girth
/// list — the same fixture values the entry face sees.
fn ring_run(girths: &[Girth]) -> Vec<u8> {
    let chunk = OutsideChunk;
    let mut flood = WaypointFlood::default();
    let mut gener = waypoint_gen::WaypointGenerator::new();
    let mut navmesh = Vec::new();
    let mut provider = PerGirthPhysics {
        physics: ScenePhysics {
            slabs: slope_slabs(),
            max_step: 0.6,
            girth_dims: girth_dims(0.5),
        },
    };
    let ok = waypoint_gen::navmesh_processor::process_in_background(
        &mut flood,
        &mut gener,
        girths,
        (&CHUNK_BB.0, &CHUNK_BB.1),
        &chunk,
        "slope",
        &[centre_seed()],
        &[entity_point()],
        None,
        &mut provider,
        &|| false,
        0,
        &mut navmesh,
    );
    assert!(ok);
    navmesh
}

/// The version-0 record reader (`waypoint_view.cpp:197-218`): each
/// record is the 16-byte header, `numWaypoints` 12-byte waypoint
/// headers and `numEdges` 12-byte vertex entries.
fn parse_records(blob: &[u8]) -> Vec<(i32, f32, i32, i32)> {
    let mut records = Vec::new();
    let mut at = 0usize;
    while at < blob.len() {
        assert!(at + 16 <= blob.len(), "record header truncated");
        let read_i32 = |a: usize| i32::from_le_bytes(blob[a..a + 4].try_into().unwrap());
        let version = read_i32(at);
        let record_girth = f32::from_le_bytes(blob[at + 4..at + 8].try_into().unwrap());
        let num_waypoints = read_i32(at + 8);
        let num_edges = read_i32(at + 12);
        assert_eq!(version, 0, "version-0 record");
        at += 16 + (num_waypoints as usize) * 12 + (num_edges as usize) * 12;
        assert!(at <= blob.len(), "record stream truncated");
        records.push((version, record_girth, num_waypoints, num_edges));
    }
    records
}

// ---------------------------------------------------------------------------
// The regression.
// ---------------------------------------------------------------------------

#[test]
fn the_navgen_entry_drives_bw10_generation_byte_for_byte() {
    let mut manager = EntryManager::new();
    let flood = RealFlood::new();
    let girths = vec![0.5f32, 0.8];

    let mut processor = NavmeshProcessor::new(OutsideChunk, flood, &mut manager, girths);
    assert!(processor.has_locks(), "the outside chunk locks its ring");
    assert_eq!(processor.girths().len(), 2);

    // the background arm: flood + generate per girth, appending records
    assert!(processor.process_in_background(&mut manager, &|| false));
    // the main-thread arm: the shell passes the background result on
    assert!(processor.process_in_main_thread(&mut manager, true));

    let entry_blob = processor.navmesh().to_vec();
    let records = parse_records(&entry_blob);
    assert_eq!(records.len(), 2, "one record per girth");
    assert_eq!(records[0].1, 0.5, "first record carries its girth");
    assert_eq!(records[1].1, 0.8, "second record carries its girth");

    // the entry blob is byte-for-byte the standalone BW-10 ring run
    // over the same scene: the entry calls the same navigation
    // generation face, not a reimplementation
    let ring_blob = ring_run(&[girth(0.5), girth(0.8)]);
    assert_eq!(
        entry_blob.len(),
        ring_blob.len(),
        "entry and ring blobs agree in size"
    );
    assert!(
        entry_blob == ring_blob,
        "entry blob equals the BW-10 ring run"
    );

    processor.cleanup(&mut manager).unwrap();
    assert!(!processor.has_locks());
}

#[test]
fn the_entry_records_match_the_standalone_single_girth_runs() {
    let mut manager = EntryManager::new();
    let mut processor = NavmeshProcessor::new(
        OutsideChunk,
        RealFlood::new(),
        &mut manager,
        vec![0.5f32, 0.8],
    );
    assert!(processor.process_in_background(&mut manager, &|| false));

    let records = parse_records(processor.navmesh());
    let single_narrow = parse_records(&ring_run(std::slice::from_ref(&girth(0.5))));
    let single_wide = parse_records(&ring_run(std::slice::from_ref(&girth(0.8))));
    assert_eq!(records[0], single_narrow[0], "girth 0.5 record standalone");
    assert_eq!(records[1], single_wide[0], "girth 0.8 record standalone");
}

#[test]
fn a_failed_flood_stops_the_entry_ring() {
    struct DryFlood(RealFlood);

    impl DropPhysics for DryFlood {
        fn drop_point(&mut self, point: Vector3) -> Option<f32> {
            self.0.drop_point(point)
        }
    }

    impl FloodController for DryFlood {
        fn flood(&mut self, _girth: f32, _entity_points: &[Vector3]) -> bool {
            // `ChunkFlooder::flood` failing (a blocked seed set)
            false
        }

        fn stage(&self) -> FloodSnapshot {
            self.0.stage()
        }
    }

    let mut manager = EntryManager::new();
    let mut processor = NavmeshProcessor::new(
        OutsideChunk,
        DryFlood(RealFlood::new()),
        &mut manager,
        vec![0.5f32],
    );
    assert!(!processor.process_in_background(&mut manager, &|| false));
    assert!(
        processor.navmesh().is_empty(),
        "a failed flood leaves no records"
    );
}

#[test]
fn an_abort_before_the_first_girth_touches_nothing() {
    let mut manager = EntryManager::new();
    let flood = RealFlood::new();
    let mut processor = NavmeshProcessor::new(OutsideChunk, flood, &mut manager, vec![0.5f32]);
    assert!(!processor.process_in_background(&mut manager, &|| true));
    assert!(processor.navmesh().is_empty());
}
