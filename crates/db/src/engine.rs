//! The engine factory (`lib/db_storage/db_engine_creator.{hpp,cpp}`): the
//! DBApp builds its storage engine on demand from the configured
//! `<db><type>` name, and every backend answers exactly one name. Only the
//! engines that are linked in answer at all — a configured name no creator
//! answers to fails the startup with the reference's message
//! (`DBApp::initDatabase: Failed to create database of type: %s`,
//! `dbapp.cpp:434-438`).
//!
//! The reference registers each creator from a static initialiser, so the
//! binary's link set decides which engines exist (`xml_engine_creator.cpp`
//! and `mysql_engine_creator.cpp` sit beside the app for exactly that
//! reason). Rust has no static initialisers: a backend crate calls
//! [`register`] (the db-postgres driver does, `db_postgres`
//! `register_database_engine`), and this crate seeds the XML creator — the
//! reference's default backend — into the registry itself.
//!
//! Two more departures from the reference walk, both recorded honestly:
//!
//! * `createImpl` returning NULL makes the reference fall through to the
//!   next creator. The port looks the creator up by name first and hands
//!   the engine data to that one creator, so a failed engine construction
//!   reports its own failure (`DbError`) instead of silently falling
//!   through to a creator whose name could not have matched anyway.
//! * `createInstance` with no engines registered logs a warning and
//!   returns NULL; the port folds that outcome into the same
//!   [`DbError::UnknownBackend`] the DBApp failure path already reports.

use std::sync::{Mutex, OnceLock};

use crate::config::DatabaseConfig;
use crate::error::DbError;
use crate::storage::EntityStorage;
use crate::xml_database::XmlDatabase;
use entitydef::entity_map::EntityDescriptionMap;

/// The engine machinery a creator builds from (`DatabaseEngineData`,
/// `db_engine_creator.hpp`): the reference carries the network interface
/// and the dispatcher the engine attaches to; the port's engines are
/// constructed from the storage configuration and the parsed def map
/// (`XMLDatabase` indexes over `EntityDescriptionMap`), so the data owns
/// them.
pub struct DatabaseEngineData {
    /// The storage configuration the DBApp started with.
    pub config: DatabaseConfig,
    /// The parsed entity definitions the engine indexes over.
    pub defs: EntityDescriptionMap,
}

/// `createImpl`: builds the engine, or fails with the engine's own error
/// (a PostgreSQL driver that cannot reach its server, say).
pub type EngineFactory = fn(DatabaseEngineData) -> Result<Box<dyn EntityStorage>, DbError>;

/// One backend's registration (`DatabaseEngineCreator`): a type name and
/// the factory that builds that engine.
pub struct DatabaseEngineCreator {
    type_name: &'static str,
    create_impl: EngineFactory,
}

impl DatabaseEngineCreator {
    /// `DatabaseEngineCreator( typeName )`.
    pub const fn new(type_name: &'static str, create_impl: EngineFactory) -> Self {
        Self {
            type_name,
            create_impl,
        }
    }

    /// The `<db><type>` name this creator answers to.
    pub const fn type_name(&self) -> &'static str {
        self.type_name
    }
}

/// The built-in XML creator (`XMLEngineCreator`, `xml_engine_creator.cpp`):
/// `createImpl` just constructs `new XMLDatabase()`. The reference's
/// production-mode warning ("The XML database is suitable for
/// demonstrations and evaluations only") belongs to the app layer
/// (`DBAppConfig::isProduction`), which the db crate does not carry.
static XML_ENGINE_CREATOR: DatabaseEngineCreator =
    DatabaseEngineCreator::new("xml", create_xml_engine);

fn create_xml_engine(data: DatabaseEngineData) -> Result<Box<dyn EntityStorage>, DbError> {
    Ok(Box::new(XmlDatabase::new(data.defs)))
}

/// The creator registry (`g_pDatabaseEnginesCollection`): registration
/// order, first match wins.
static ENGINES: OnceLock<Mutex<Vec<&'static DatabaseEngineCreator>>> = OnceLock::new();

fn registry() -> &'static Mutex<Vec<&'static DatabaseEngineCreator>> {
    ENGINES.get_or_init(|| Mutex::new(vec![&XML_ENGINE_CREATOR]))
}

/// Registers a creator. The backend crates call this from their own link
/// surface — `db_postgres::register_database_engine` — standing in for the
/// reference's static initialiser.
pub fn register(creator: &'static DatabaseEngineCreator) {
    registry()
        .lock()
        .expect("the engine registry is never poisoned")
        .push(creator);
}

/// `DatabaseEngineCreator::createInstance`: builds the engine the
/// configuration selects. An empty type name matches the first creator the
/// way the reference's `type.empty() || type == typeName_` does (the
/// port's config names are never empty, the arm stays for the reference
/// shape); a name no linked creator answers to is
/// [`DbError::UnknownBackend`] — the DBApp's
/// "Failed to create database of type" startup failure.
pub fn create_instance(data: DatabaseEngineData) -> Result<Box<dyn EntityStorage>, DbError> {
    let requested = data.config.backend.config_name();
    let engines = registry()
        .lock()
        .expect("the engine registry is never poisoned");
    let creator = engines
        .iter()
        .copied()
        .find(|creator| requested.is_empty() || requested == creator.type_name)
        .ok_or_else(|| DbError::UnknownBackend(requested.to_owned()))?;
    (creator.create_impl)(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PostgresConnection;
    use crate::storage::{EntityKey, MemoryStorage};

    /// The stand-in mysql `createImpl`: a seeded in-memory backend, the
    /// shape any registered creator may return.
    fn create_mysql_engine(_data: DatabaseEngineData) -> Result<Box<dyn EntityStorage>, DbError> {
        let mut engine = MemoryStorage::new();
        engine.insert(crate::EntityRecord {
            type_id: 1,
            db_id: 7,
            values: Vec::new(),
        });
        Ok(Box::new(engine))
    }

    fn data(backend: &str) -> DatabaseEngineData {
        DatabaseEngineData {
            config: DatabaseConfig::from_type_name(backend).unwrap(),
            defs: EntityDescriptionMap::default(),
        }
    }

    #[test]
    fn the_default_registry_answers_xml_and_builds_its_engine() {
        // The XML engine is linked by construction; the built engine serves
        // the storage contract.
        let engine = create_instance(data("xml")).unwrap();
        assert_eq!(engine.all_entities(), Ok(Vec::new()));
    }

    #[test]
    fn a_name_no_creator_answers_to_fails_the_startup() {
        // The postgresql name is selectable in the config but this binary
        // links no postgresql creator (the driver crate registers it) —
        // the registry miss is the startup failure, with the configured
        // string.
        let err = create_instance(data("postgresql")).err().unwrap();
        assert_eq!(err, DbError::UnknownBackend("postgresql".to_owned()));
        assert_eq!(
            err.to_string(),
            "Failed to create database of type: postgresql"
        );
    }

    #[test]
    fn a_registered_creator_extends_the_link_set() {
        // A backend crate's registration makes its name answerable, and
        // only that name. The stand-in mysql creator (the shape the
        // db-mysql driver will register when it lands) hands back the
        // in-memory backend: a creator may build any [`EntityStorage`] it
        // owns.
        static MYSQL_ENGINE_CREATOR: DatabaseEngineCreator =
            DatabaseEngineCreator::new("mysql", create_mysql_engine);
        register(&MYSQL_ENGINE_CREATOR);

        let engine = create_instance(data("mysql")).unwrap();
        assert_eq!(
            engine.get_entity(&EntityKey {
                type_id: 1,
                db_id: 7,
            }),
            Ok(Some(crate::EntityRecord {
                type_id: 1,
                db_id: 7,
                values: Vec::new(),
            })),
        );
        // The other names still answer the way they did: xml linked,
        // postgresql still without a creator in this binary.
        assert!(create_instance(data("xml")).is_ok());
        assert_eq!(
            create_instance(data("postgresql")).err().unwrap(),
            DbError::UnknownBackend("postgresql".to_owned()),
        );
    }

    #[test]
    fn the_xml_creator_builds_the_default_backend_shape() {
        // The creator's engine carries the XML default config: the same
        // face `DatabaseConfig::default()` reports.
        assert_eq!(
            data("xml").config.backend,
            crate::config::StorageBackend::Xml
        );
        // And the postgres settings ride along untouched for the
        // postgresql creator to read.
        assert_eq!(
            data("postgresql").config.postgres,
            PostgresConnection::default()
        );
    }
}
