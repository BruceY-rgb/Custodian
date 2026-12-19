// Buildx's docker driver speaks Control over the authenticated Engine socket.
mod wire;
use super::{engine_key, http, trust::Endpoint, Result};
use std::time::Duration;
use wire::{Client, BAD};

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(super) struct Record {
    pub id: String,
    pub parents: Vec<String>,
    pub mutable: bool,
    pub in_use: bool,
    pub shared: bool,
    pub size: i64,
    pub kind: String,
    pub created_ns: i64,
    pub last_ns: Option<i64>,
    pub uses: i64,
}
impl TryFrom<wire::Row> for Record {
    type Error = String;
    fn try_from(mut r: wire::Row) -> Result<Self> {
        r.parents.sort_unstable();
        if !r.parent.is_empty() && !r.parents.contains(&r.parent) {
            return Err(BAD.into());
        }
        Ok(Self {
            id: r.id,
            parents: r.parents,
            mutable: r.mutable,
            in_use: r.in_use,
            shared: r.shared,
            size: r.size,
            kind: r.kind,
            created_ns: r.created.ok_or(BAD)?.ns()?,
            last_ns: r.last.map(wire::Stamp::ns).transpose()?,
            uses: r.uses,
        })
    }
}
async fn usage(client: &mut Client, filter: Vec<String>) -> Result<Vec<Record>> {
    let response = wire::usage(client, filter).await?;
    let mut rows = response
        .records
        .into_iter()
        .map(Record::try_from)
        .collect::<Result<Vec<_>>>()?;
    rows.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    Ok(rows)
}
pub(super) struct Inventory {
    pub rows: Vec<Record>,
    pub supported: bool,
}
async fn inventory(client: &mut Client) -> Result<Inventory> {
    let info = wire::info(client).await?;
    let supported = info.buildkit.is_some_and(|v| v.version == "v0.34.0");
    Ok(Inventory {
        rows: usage(client, vec![]).await?,
        supported,
    })
}

pub(super) fn read(
    endpoint: &Endpoint,
    minor: u32,
    key: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Inventory> {
    session(endpoint, minor, key, cancelled, |mut client| async move {
        inventory(&mut client).await
    })
}

fn session<T, F: std::future::Future<Output = Result<T>>>(
    endpoint: &Endpoint,
    minor: u32,
    key: &str,
    cancelled: &dyn Fn() -> bool,
    run: impl FnOnce(Client) -> F,
) -> Result<T> {
    if cancelled() {
        return Err(BAD.into());
    }
    let mut stream = endpoint.connect()?;
    if engine_key(&http::get(
        &mut stream,
        minor,
        http::Query::Info,
        cancelled,
    )?)? != key
        || cancelled()
    {
        return Err(BAD.into());
    }
    stream.set_nonblocking(true).map_err(|_| BAD)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| BAD)?;
    rt.block_on(async {
        let task = async { run(wire::open(stream, minor).await?).await };
        let mut pending = std::pin::pin!(tokio::time::timeout(Duration::from_secs(15), task));
        while !cancelled() {
            if let Ok(done) = tokio::time::timeout(Duration::from_millis(100), &mut pending).await {
                return done.map_err(|_| BAD)?;
            }
        }
        Err(BAD.into())
    })
}

// BuildKit parses multiple filter entries as alternatives. Keep the complete
// conjunction in one expression, with no free-form fields or shortened IDs.
fn request(row: &Record, time_ns: i64) -> Result<wire::Single> {
    const KEEP: i64 = 604_801_000_000_000;
    if row.id.len() != 25
        || !row
            .id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        || !matches!(
            row.kind.as_str(),
            "regular" | "source.local" | "source.git.checkout"
        )
        || row.mutable
        || row.in_use
        || row.shared
        || row.size <= 0
        || row.created_ns <= 0
        || row
            .last_ns
            .is_none_or(|t| t < row.created_ns || time_ns.saturating_sub(t) < KEEP)
    {
        return Err(BAD.into());
    }
    Ok(wire::Single {
        filter: format!("id=={},immutable,private,type=={}", row.id, row.kind),
        keep_ns: KEEP,
    })
}

pub(super) struct Target<'a> {
    pub record: &'a Record,
    pub graph: &'a [Record],
    pub dispatched: &'a std::cell::Cell<bool>,
}
impl Target<'_> {
    pub fn submit(
        &self,
        endpoint: &Endpoint,
        minor: u32,
        key: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<String>> {
        session(endpoint, minor, key, cancelled, |mut client| async move {
            self.apply(&mut client, || endpoint.verify().is_ok() && !cancelled())
                .await
        })
    }
    async fn apply(
        &self,
        client: &mut Client,
        allowed: impl Fn() -> bool,
    ) -> Result<Option<String>> {
        let single = request(self.record, super::now() * 1_000_000)?;
        // Prove the exact filter on the read API first. Last, require the
        // complete graph again on this very connection, including all children.
        if usage(client, vec![single.filter.clone()]).await? != std::slice::from_ref(self.record) {
            return Err(BAD.into());
        }
        let fresh = inventory(client).await?;
        if !fresh.supported
            || fresh.rows != self.graph
            || fresh
                .rows
                .iter()
                .any(|r| r.parents.contains(&self.record.id))
            || fresh
                .rows
                .iter()
                .filter(|r| r.id == self.record.id)
                .ne(std::iter::once(self.record))
            || !allowed()
        {
            return Err(BAD.into());
        }
        self.dispatched.set(true);
        let response = wire::prune_one(client, single).await?;
        let Some(reply) = response else {
            return Ok(None);
        };
        let mut ack = Record::try_from(reply)?;
        // v0.34 omits RecordType in prune notifications.
        if ack.kind.is_empty() {
            ack.kind = self.record.kind.clone()
        }
        if &ack != self.record {
            return Err(BAD.into());
        }
        Ok(Some(ack.id))
    }
}

#[cfg(test)]
mod tests;
