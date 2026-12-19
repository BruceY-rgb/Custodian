// Opt-in, aggregate-only probe. No object names, identifiers or raw payloads.
#[cfg(target_os = "macos")]
fn main() -> Result<(), String> {
    let v = custodian_platform::docker::scan(&|| false)?;
    println!(
        "API {} disk={} bytes, {} ms",
        v["version"],
        v["diskBytes"],
        v["finishedAt"].as_i64().unwrap() - v["startedAt"].as_i64().unwrap()
    );
    for g in v["groups"].as_array().unwrap() {
        let rows = g["rows"].as_array().unwrap();
        if g["kind"] == "cache" {
            println!(
                "mutable={} immutable={} eligible={} edges={}",
                rows.iter().filter(|r| r["mutable"] == true).count(),
                rows.iter().filter(|r| r["mutable"] == false).count(),
                rows.iter().filter(|r| r["eligible"] == true).count(),
                rows.iter()
                    .filter_map(|r| r["parents"].as_array())
                    .map(Vec::len)
                    .sum::<usize>()
            );
        }
        println!("{} count={} bytes={} estimate={} unknown={} unreferenced={} dangling={} review={} dated={} warning={}",g["kind"],rows.len(),g["bytes"],g["reclaimable"],
            rows.iter().filter(|r|r["state"]=="unknown").count(),
            rows.iter().filter(|r|r["unreferenced"]==true).count(),
            rows.iter().filter(|r|r["dangling"]==true).count(),
            rows.iter().filter(|r|r["state"]=="review").count(),
            rows.iter().filter(|r|r["at"].is_number()).count(),g["warning"]);
    }
    Ok(())
}
#[cfg(not(target_os = "macos"))]
fn main() {}
