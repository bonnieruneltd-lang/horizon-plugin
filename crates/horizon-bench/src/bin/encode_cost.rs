use horizon_persistence::{atomic_write, read_exact_file};
use horizon_server::net::state::ClientboundId;
use horizon_server::world::chunk::{decode_chunk_data, encode_chunk_data, ChunkColumn};
use horizon_server::world::fixture;
use horizon_server::world::store::{decode_columns, encode_columns, RegionColumns};
use horizon_ui::clientbound;
use std::hint::black_box;
use std::time::{Duration, Instant};

const RUNS: usize = 5;

fn main() {
    let id = ClientboundId(clientbound::CHUNK_DATA);
    println!(
        "run,columns,encoded_bytes,encode_us,decode_us,encode_ns_per_column,decode_ns_per_column"
    );
    let mut fixtures = Vec::new();
    let mut payloads = Vec::new();

    for count in [1usize, 8, 64, 256] {
        let columns = make_columns(count);
        let encoded = encode_columns(&columns).expect("fixture columns encode");
        let bytes = encoded.len();
        let mut encode_samples = Vec::with_capacity(RUNS);
        let mut decode_samples = Vec::with_capacity(RUNS);
        for run in 1..=RUNS {
            let start = Instant::now();
            black_box(encode_columns(black_box(&columns)).expect("encode"));
            encode_samples.push(start.elapsed());

            let start = Instant::now();
            black_box(decode_columns(black_box(&encoded)).expect("decode"));
            decode_samples.push(start.elapsed());
            println!(
                "{run},{count},{bytes},{:.3},{:.3},{:.1},{:.1}",
                micros(encode_samples[run - 1]),
                micros(decode_samples[run - 1]),
                encode_samples[run - 1].as_nanos() as f64 / count as f64,
                decode_samples[run - 1].as_nanos() as f64 / count as f64,
            );
        }
        print_stats(&format!("encode_columns_{count}"), &encode_samples);
        print_stats(&format!("decode_columns_{count}"), &decode_samples);
        if count == 64 {
            fixtures = columns.values().cloned().collect();
            payloads = fixtures
                .iter()
                .map(|column| encode_chunk_data(id, column).expect("chunk payload"))
                .collect();
        }
    }

    let columns = make_columns(64);
    let encoded = encode_columns(&columns).expect("64 columns encode");
    let path = std::env::temp_dir().join(format!(
        "horizon-encode-cost-{}-{}.region",
        std::process::id(),
        std::thread::current().name().unwrap_or("main")
    ));

    let mut atomic_samples = Vec::with_capacity(RUNS);
    let mut load_decode_samples = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let start = Instant::now();
        atomic_write(&path, black_box(&encoded)).expect("atomic write");
        atomic_samples.push(start.elapsed());

        let start = Instant::now();
        let loaded = read_exact_file(&path).expect("read region file");
        black_box(decode_columns(black_box(&loaded)).expect("decode loaded bytes"));
        load_decode_samples.push(start.elapsed());
    }
    let _ = std::fs::remove_file(&path);
    print_stats("atomic_write_64", &atomic_samples);
    print_stats("load_plus_decode_64", &load_decode_samples);

    let mut encode_stage = Vec::with_capacity(RUNS);
    let mut decode_stage = Vec::with_capacity(RUNS);
    let mut section_stage = Vec::with_capacity(RUNS);
    let mut block_palette_stage = Vec::with_capacity(RUNS);
    let mut non_air_stage = Vec::with_capacity(RUNS);
    let mut paired_encode_totals = Vec::with_capacity(RUNS);
    let mut paired_decode_totals = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let start = Instant::now();
        black_box(encode_columns(black_box(&columns)).expect("encode 64 columns"));
        paired_encode_totals.push(start.elapsed());

        let start = Instant::now();
        for column in &fixtures {
            black_box(encode_chunk_data(id, black_box(column)).expect("encode chunk"));
        }
        encode_stage.push(start.elapsed());

        let start = Instant::now();
        black_box(decode_columns(black_box(&encoded)).expect("decode 64 columns"));
        paired_decode_totals.push(start.elapsed());

        let start = Instant::now();
        for payload in &payloads {
            black_box(
                decode_chunk_data(id, fixture::layout(), black_box(payload)).expect("decode chunk"),
            );
        }
        decode_stage.push(start.elapsed());

        let start = Instant::now();
        for column in &fixtures {
            let mut out = Vec::with_capacity(16 * 1024);
            for section in column.sections() {
                section
                    .write(
                        horizon_server::world::palette::PalettePolicy::Auto,
                        &mut out,
                    )
                    .expect("write section");
                black_box(&out);
                out.clear();
            }
        }
        section_stage.push(start.elapsed());

        let start = Instant::now();
        for column in &fixtures {
            let mut out = Vec::with_capacity(16 * 1024);
            for section in column.sections() {
                horizon_server::world::palette::encode(
                    section.blocks(),
                    horizon_server::world::palette::BLOCK_STATES,
                    horizon_server::world::palette::PalettePolicy::Auto,
                    &mut out,
                )
                .expect("encode block palette");
                black_box(&out);
                out.clear();
            }
        }
        block_palette_stage.push(start.elapsed());

        let start = Instant::now();
        for column in &fixtures {
            for section in column.sections() {
                black_box(section.non_air());
            }
        }
        non_air_stage.push(start.elapsed());
    }
    print_stats("chunk_encode_64_columns", &encode_stage);
    print_stats("chunk_decode_64_columns", &decode_stage);
    print_stats("section_write_64x24", &section_stage);
    print_stats("block_palette_encode_64x24", &block_palette_stage);
    print_stats("non_air_scan_64x24", &non_air_stage);

    let total_encode = median_duration(&paired_encode_totals);
    let total_decode = median_duration(&paired_decode_totals);
    let chunk_encode = median_duration(&encode_stage);
    let chunk_decode = median_duration(&decode_stage);
    let sections = median_duration(&section_stage);
    let block_palette = median_duration(&block_palette_stage);
    let non_air = median_duration(&non_air_stage);
    println!(
        "stage_shares_64_pct,chunk_encode_of_store_encode={:.2},section_write_of_store_encode={:.2},block_palette_of_store_encode={:.2},non_air_scan_of_store_encode={:.2},chunk_decode_of_store_decode={:.2}",
        percent(chunk_encode, total_encode),
        percent(sections, total_encode),
        percent(block_palette, total_encode),
        percent(non_air, total_encode),
        percent(chunk_decode, total_decode),
    );
    println!(
        "paired_stage_medians_us,encode_columns_64={:.3},chunk_encode_64={:.3},decode_columns_64={:.3},chunk_decode_64={:.3},section_write_64x24={:.3},block_palette_encode_64x24={:.3},non_air_scan_64x24={:.3}",
        micros(total_encode),
        micros(chunk_encode),
        micros(total_decode),
        micros(chunk_decode),
        micros(sections),
        micros(block_palette),
        micros(non_air),
    );
    println!("scope,64-column synthetic fixture; section/palette/non-air stages are isolated and overlap the chunk encoder, so percentages are diagnostic and not additive");
}

fn make_columns(count: usize) -> RegionColumns {
    (0..count)
        .map(|index| {
            let x = index as i32;
            let z = -(index as i32);
            let mut column: ChunkColumn = fixture::column();
            column.x = x;
            column.z = z;
            ((x, z), column)
        })
        .collect()
}

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000_000.0
}

fn median_duration(samples: &[Duration]) -> Duration {
    let mut samples = samples.to_vec();
    samples.sort_unstable();
    samples[samples.len() / 2]
}

fn percent(part: Duration, total: Duration) -> f64 {
    part.as_secs_f64() / total.as_secs_f64() * 100.0
}

fn print_stats(name: &str, samples: &[Duration]) {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let min = sorted[0];
    let max = sorted[sorted.len() - 1];
    let median = sorted[sorted.len() / 2];
    println!(
        "{name},runs={},median_us={:.3},min_us={:.3},max_us={:.3},spread_us={:.3}",
        samples.len(),
        micros(median),
        micros(min),
        micros(max),
        micros(max - min),
    );
}
