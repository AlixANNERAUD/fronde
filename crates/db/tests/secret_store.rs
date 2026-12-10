//! The secret store: where each lifetime goes, and when a secret ends.

use chrono::{Duration as Span, Utc};
use fronde_db::master_key::Backends;
use fronde_db::secret_store::{
    EphemeralScope, Kept, Label, Lifetime, MAX_IN_MEMORY, MAX_LIFETIME, RefError, SecretStore,
};
use fronde_db::secrets::{self, SOURCES};
use fronde_entity::secrets as rows;
use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};
use secrecy::{ExposeSecret as _, SecretString};
use std::sync::atomic::Ordering;
use std::time::Duration;

const ORIGIN: &str = "https://cloud.example";
const CANARY: &str = "canary-secret-store-4b81d2";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

struct Bench {
    store: SecretStore,
    db: fronde_db::DatabaseConnection,
    backends: Backends,
    key_file: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

async fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let db = fronde_db::open(&data).await.unwrap();
    let key_file = dir.path().join("master.key");
    let backends = Backends::file(&key_file);
    Bench {
        store: SecretStore::new(db.clone(), backends.clone()),
        db,
        backends,
        key_file,
        _dir: dir,
    }
}

fn scope() -> EphemeralScope {
    EphemeralScope {
        topic: "conversation".into(),
        asker: "thread:1".into(),
    }
}

const LABEL: Label<'static> = Label {
    name: "nextcloud",
    origin: ORIGIN,
};

impl Bench {
    async fn put(&self, label: Option<Label<'_>>, lifetime: Lifetime) -> anyhow::Result<Kept> {
        self.store
            .put(scope(), label, SecretString::from(CANARY), lifetime)
            .await
    }

    async fn rows(&self) -> Vec<rows::Model> {
        rows::Entity::find().all(&self.db).await.unwrap()
    }

    /// Moves the stored row's expiry into the past. The seal binds the expiry, so such a row no
    /// longer opens, which is not what these tests ask of it.
    async fn age(&self) {
        let mut row = self.rows().await.remove(0).into_active_model();
        row.expires_at = Set(Some(Utc::now() - Span::seconds(1)));
        row.update(&self.db).await.unwrap();
    }

    /// Stores a secret that has already ended.
    async fn expired(&self, name: &str) {
        secrets::store_expiring(
            &self.db,
            &self.backends,
            SOURCES,
            name,
            ORIGIN,
            &SecretString::from(CANARY),
            Some(Utc::now() - Span::seconds(1)),
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn up_to_a_day_stays_in_memory() {
    let bench = bench().await;
    for (lifetime, single_use, lasts) in [
        (Lifetime::Once, true, Span::hours(1)),
        (Lifetime::For(DAY), false, Span::hours(24)),
    ] {
        // A label changes nothing: the lifetime decides.
        let Kept::Memory {
            reference,
            expires_at,
            single_use: once,
        } = bench.put(Some(LABEL), lifetime).await.unwrap()
        else {
            panic!("{lifetime:?} was sealed");
        };
        assert_eq!(once, single_use, "{lifetime:?}");
        let left = expires_at - Utc::now();
        assert!(left <= lasts && left > lasts - Span::minutes(1), "{left}");
        let value = bench.store.take(reference.as_str(), &scope()).unwrap();
        assert_eq!(value.expose_secret(), CANARY);
        let again = bench.store.take(reference.as_str(), &scope());
        if single_use {
            assert_eq!(again.unwrap_err(), RefError);
        } else {
            assert_eq!(again.unwrap().expose_secret(), CANARY);
            let other = EphemeralScope {
                asker: "mcp:Codex".into(),
                ..scope()
            };
            assert!(bench.store.take(reference.as_str(), &other).is_err());
        }
    }
    assert!(bench.rows().await.is_empty());
    assert!(!bench.key_file.exists(), "nothing sealed, no key made");
}

#[tokio::test]
async fn longer_than_a_day_is_sealed() {
    let bench = bench().await;
    let longer = MAX_IN_MEMORY + Duration::from_secs(1);
    for (lifetime, ends) in [
        (Lifetime::For(longer), Some(Span::seconds(86_401))),
        (Lifetime::For(30 * DAY), Some(Span::days(30))),
        (Lifetime::Always, None),
    ] {
        let Kept::Sealed(seal) = bench.put(Some(LABEL), lifetime).await.unwrap() else {
            panic!("{lifetime:?} stayed in memory");
        };
        match ends {
            Some(ends) => {
                let left = seal.expires_at.unwrap() - Utc::now();
                assert!(left <= ends && left > ends - Span::minutes(1), "{left}");
            }
            None => assert_eq!(seal.expires_at, None),
        }
        let row = bench.rows().await.remove(0);
        assert_eq!(row.expires_at, seal.expires_at);
        let sealed = secrets::load_sealed(&bench.db, SOURCES).await.unwrap();
        let opened = sealed[0].open(&seal.key).unwrap();
        assert_eq!(opened.expose_secret(), CANARY);
    }
    assert_eq!(bench.store.held_in_memory(), 0);
    // Without a name and an origin there is nothing to seal it under.
    assert!(bench.put(None, Lifetime::Always).await.is_err());
    for refused in [MAX_LIFETIME + Duration::from_secs(1), Duration::ZERO] {
        assert!(
            bench
                .put(Some(LABEL), Lifetime::For(refused))
                .await
                .is_err(),
            "{refused:?}"
        );
    }
}

/// A secret stored by name is sealed however short its life.
#[tokio::test]
async fn a_named_secret_is_sealed_however_short() {
    let bench = bench().await;
    let seal = bench
        .store
        .seal(
            "nextcloud",
            ORIGIN,
            &SecretString::from(CANARY),
            Some(Duration::from_secs(60 * 60)),
        )
        .await
        .unwrap();
    assert!(seal.key_created);
    assert_eq!(bench.rows().await.len(), 1);
}

#[tokio::test]
async fn an_expired_secret_never_opens_and_is_deleted() {
    let bench = bench().await;
    bench.expired("old").await;
    let key = bench.backends.load(&bench.db).await.unwrap().unwrap();
    let sealed = secrets::load_sealed(&bench.db, SOURCES).await.unwrap();
    let error = sealed[0].open(&key).unwrap_err().to_string();
    assert!(
        error.contains("the stored secret old expired on "),
        "{error}"
    );
    assert!(error.contains("fronde secret set old --origin"), "{error}");
    assert!(!error.contains(CANARY));
    // Missing to a listing, before and after it is gone.
    assert!(secrets::list(&bench.db, SOURCES).await.unwrap().is_empty());
    assert!(
        secrets::expired(&bench.db, SOURCES, "old")
            .await
            .unwrap()
            .is_some()
    );

    // A lookup deletes it, and keeps only that it ended.
    assert_eq!(bench.store.stored_origin("old").await.unwrap(), None);
    assert!(bench.rows().await.is_empty());
    assert!(!secrets::any_stored(&bench.db).await.unwrap());
    let purged = secrets::purged(&bench.db, SOURCES).await.unwrap();
    assert_eq!(purged.len(), 1);
    assert_eq!(purged[0].name, "old");
    assert!(
        secrets::expired(&bench.db, SOURCES, "old")
            .await
            .unwrap()
            .is_some()
    );
    assert!(!bench.store.remove("old").await.unwrap());
    assert!(
        secrets::purged(&bench.db, SOURCES)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn storing_the_name_again_forgets_that_it_expired() {
    let bench = bench().await;
    bench.expired("nextcloud").await;
    bench.store.purge_expired().await.unwrap();
    bench.put(Some(LABEL), Lifetime::Always).await.unwrap();
    assert!(
        secrets::purged(&bench.db, SOURCES)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        secrets::expired(&bench.db, SOURCES, "nextcloud")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_changed_expiry_does_not_open() {
    let bench = bench().await;
    let Kept::Sealed(seal) = bench
        .put(Some(LABEL), Lifetime::For(30 * DAY))
        .await
        .unwrap()
    else {
        panic!("not sealed");
    };
    let row = bench.rows().await.remove(0);
    for expires_at in [None, Some(Utc::now() + Span::days(365))] {
        let mut changed = row.clone().into_active_model();
        changed.expires_at = Set(expires_at);
        changed.update(&bench.db).await.unwrap();
        let sealed = secrets::load_sealed(&bench.db, SOURCES).await.unwrap();
        let error = format!("{:#}", sealed[0].open(&seal.key).unwrap_err());
        assert!(error.contains("cannot be opened"), "{error}");
    }
    bench.age().await;
    bench.store.purge_expired().await.unwrap();
    assert!(bench.rows().await.is_empty());
}

/// A rotation seals each secret again with the expiry it had.
#[tokio::test]
async fn rotation_keeps_the_expiry() {
    let bench = bench().await;
    let Kept::Sealed(seal) = bench
        .put(Some(LABEL), Lifetime::For(30 * DAY))
        .await
        .unwrap()
    else {
        panic!("not sealed");
    };
    fronde_db::master_key::rotate(&bench.db, &bench.backends)
        .await
        .unwrap();
    assert_eq!(bench.rows().await[0].expires_at, seal.expires_at);
    let key = bench.backends.load(&bench.db).await.unwrap().unwrap();
    let sealed = secrets::load_sealed(&bench.db, SOURCES).await.unwrap();
    assert_eq!(sealed[0].open(&key).unwrap().expose_secret(), CANARY);
}

/// A database from before expiries: its secrets read, to read only, as kept until removed, and
/// still open once the migration adds the column.
#[tokio::test]
async fn a_database_from_before_expiries() {
    use fronde_migration::{Migrator, MigratorTrait};
    let bench = bench().await;
    bench.put(Some(LABEL), Lifetime::Always).await.unwrap();
    // Back to the schema without the column.
    let all = Migrator::migrations();
    let added = all
        .iter()
        .position(|migration| migration.name() == "m20261210_000016_secret_expiry")
        .expect("the migration that adds the expiry");
    Migrator::down(&bench.db, Some((all.len() - added) as u32))
        .await
        .unwrap();
    let key = bench.backends.load(&bench.db).await.unwrap().unwrap();
    secrets::check_key(&bench.db, &key).await.unwrap();
    let sealed = secrets::load_sealed_read_only(&bench.db, SOURCES)
        .await
        .unwrap();
    assert_eq!(sealed[0].expires_at, None);
    assert_eq!(sealed[0].open(&key).unwrap().expose_secret(), CANARY);

    Migrator::up(&bench.db, None).await.unwrap();
    let sealed = secrets::load_sealed(&bench.db, SOURCES).await.unwrap();
    assert_eq!(sealed[0].expires_at, None);
    assert_eq!(sealed[0].open(&key).unwrap().expose_secret(), CANARY);
}

#[tokio::test]
async fn reserve_consumes_only_a_sent_secret_and_blocks_concurrent_use() {
    let bench = bench().await;
    let Kept::Memory { reference, .. } = bench.put(None, Lifetime::Once).await.unwrap() else {
        panic!("expected in-memory secret");
    };
    let ref_str = reference.as_str();

    // Holding a reservation blocks a second concurrent reservation or take, and dropping releases it.
    let first = bench.store.reserve(ref_str, &scope()).unwrap();
    assert_eq!(first.value().expose_secret(), CANARY);
    assert!(bench.store.reserve(ref_str, &scope()).is_err());
    assert!(bench.store.take(ref_str, &scope()).is_err());
    drop(first);

    // A target that proves it did not use a sent value leaves it.
    let unused = bench.store.reserve(ref_str, &scope()).unwrap();
    unused.sent().store(true, Ordering::Release);
    unused.release();

    // After release, it can be reserved again, and a sent one is consumed by the drop.
    let second = bench.store.reserve(ref_str, &scope()).unwrap();
    assert_eq!(second.value().expose_secret(), CANARY);
    second.sent().store(true, Ordering::Release);
    drop(second);
    assert!(bench.store.reserve(ref_str, &scope()).is_err());
    assert!(bench.store.take(ref_str, &scope()).is_err());

    // A 24h secret stays reusable regardless of reserve/drop/consume.
    let Kept::Memory { reference, .. } = bench
        .put(None, Lifetime::For(Duration::from_secs(24 * 60 * 60)))
        .await
        .unwrap()
    else {
        panic!("expected in-memory secret");
    };
    let day_ref = reference.as_str();
    let a = bench.store.reserve(day_ref, &scope()).unwrap();
    let b = bench.store.reserve(day_ref, &scope()).unwrap();
    assert_eq!(a.value().expose_secret(), CANARY);
    assert_eq!(b.value().expose_secret(), CANARY);
    a.sent().store(true, Ordering::Release);
    drop(a);
    drop(b);
    assert_eq!(
        bench.store.take(day_ref, &scope()).unwrap().expose_secret(),
        CANARY
    );
}

async fn seal(store: &SecretStore, name: &str, value: &str, lifetime: Option<Duration>) {
    let value = SecretString::from(value);
    store.seal(name, ORIGIN, &value, lifetime).await.unwrap();
}

/// What a log must not show follows the store: what was sealed before it is read once with the
/// key, then each write and each expiry. What another process stores shows at the next read.
#[tokio::test]
async fn values_follow_what_this_store_seals_and_removes() {
    let bench = bench().await;
    let other = SecretStore::new(bench.db.clone(), bench.backends.clone());
    let values = |store: &SecretStore| {
        let mut values: Vec<String> = store
            .values()
            .iter()
            .map(|value| value.expose_secret().to_owned())
            .collect();
        values.sort();
        values
    };
    seal(&other, "before", "sealed-before", None).await;
    assert_eq!(values(&bench.store), Vec::<String>::new());
    let key = bench.backends.load(&bench.db).await.unwrap();
    bench.store.read_sealed(key.as_deref()).await.unwrap();
    assert_eq!(values(&bench.store), ["sealed-before"]);

    seal(&bench.store, "before", "replaced", None).await;
    seal(&bench.store, "after", "set-after", Some(DAY * 2)).await;
    seal(&other, "elsewhere", "stored-elsewhere", None).await;
    assert_eq!(values(&bench.store), ["replaced", "set-after"]);

    assert!(bench.store.remove("before").await.unwrap());
    // A second is the shortest a sealed secret's end can be told apart from now.
    seal(
        &bench.store,
        "after",
        "set-after",
        Some(Duration::from_secs(1)),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_eq!(values(&bench.store), Vec::<String>::new());
}
