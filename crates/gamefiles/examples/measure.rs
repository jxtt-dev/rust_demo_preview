//! Builds the models of a list of prefabs and prints one line for each:
//! `measure <install folder> <file with one prefab path per line> [texture limit] [output folder]`.
//!
//! With a texture limit it also reads every texture once. With an output folder it
//! keeps the model files, numbered by line.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::Path;
use std::time::Instant;

use demo_parser_gamefiles::GameAssets;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let install = arguments.next().ok_or("name the install folder")?;
    let list = std::fs::read_to_string(arguments.next().ok_or("name the list")?)?;
    let limit: Option<u32> = arguments.next().map(|text| text.parse()).transpose()?;
    let folder = arguments.next();
    let mut out = std::io::stdout().lock();

    let started = Instant::now();
    let game = GameAssets::open(Path::new(&install))?;
    writeln!(
        out,
        "# opened in {:.1} ms, {} prefabs",
        started.elapsed().as_secs_f64() * 1000.0,
        game.prefabs().count()
    )?;
    writeln!(
        out,
        "# prefab\tresult\tms\tbytes\tparts\tvertices\tlevels\tmin\tmax\tmissing\tnotes"
    )?;
    let mut textures = BTreeSet::new();
    let (mut bytes, mut models) = (0, 0);
    let started = Instant::now();
    for (number, prefab) in list.lines().map(str::to_lowercase).enumerate() {
        let start = Instant::now();
        match game.model(&prefab, 0) {
            Ok(model) => {
                let levels: Vec<String> = model
                    .levels
                    .iter()
                    .map(|level| {
                        let (noted, drawn, error) = (level.noted, level.triangles, level.error);
                        format!("{noted}:{drawn}@{error:.6}")
                    })
                    .collect();
                writeln!(
                    out,
                    "{prefab}\tok\t{:.2}\t{}\t{}\t{}\t{}\t{:.3?}\t{:.3?}\t{}\t{}",
                    start.elapsed().as_secs_f64() * 1000.0,
                    model.bytes.len(),
                    model.parts,
                    model.vertices,
                    levels.join(" "),
                    model.min,
                    model.max,
                    model.missing_meshes,
                    model.notes.join("; ")
                )?;
                if let Some(folder) = &folder {
                    let name = format!("{number}.rdpm");
                    std::fs::write(Path::new(folder).join(name), &model.bytes)?;
                }
                bytes += model.bytes.len();
                models += 1;
                textures.extend(model.textures);
            }
            Err(error) => writeln!(out, "{prefab}\t{error}")?,
        }
    }
    writeln!(
        out,
        "# {models} models, {bytes} bytes, {:.0} ms, {} textures",
        started.elapsed().as_secs_f64() * 1000.0,
        textures.len()
    )?;
    if let Some(limit) = limit {
        let started = Instant::now();
        let mut bytes = 0;
        for texture in &textures {
            match game.texture(texture, limit) {
                Ok(file) => bytes += file.len(),
                Err(error) => writeln!(out, "# {texture}: {error}")?,
            }
        }
        writeln!(
            out,
            "# textures up to {limit}: {bytes} bytes, {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        )?;
    }
    Ok(())
}
