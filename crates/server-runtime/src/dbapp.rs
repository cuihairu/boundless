//! The DBApp role: storage startup and the engine report
//! (`server/dbapp/dbapp.cpp`).
//!
//! At startup the reference DBApp reads the configured database type and
//! creates the engine for it (`DatabaseEngineCreator::createInstance`), then
//! reports the engine it is running on
//! (`DBENGINE_INFO_MSG("Database engine = %s\n", databaseType.c_str())`,
//! `dbapp.cpp:427-440`). A `<db><type>` no engine factory answers to fails
//! the init with "Failed to create database of type: %s". This module
//! carries that startup surface; the entity operations land with the
//! BW-09-01 lane.

use db::DbError;
use db::EntityStorage;
use db::config::{DatabaseConfig, StorageBackend};
use db::engine::{DatabaseEngineData, create_instance};
use entitydef::entity_map::EntityDescriptionMap;

/// The DBApp process state: the storage configuration it started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbApp {
    config: DatabaseConfig,
}

impl DbApp {
    /// `DBApp::init` — starts the app on the given storage configuration.
    pub fn init(config: DatabaseConfig) -> Self {
        Self { config }
    }

    /// The XML bootstrap path: builds the config from the raw `<db><type>`
    /// string. Unknown names fail the init the way the reference does.
    pub fn init_from_type_name(name: &str) -> Result<Self, DbError> {
        Ok(Self::init(DatabaseConfig::from_type_name(name)?))
    }

    /// The storage configuration this app started with.
    pub fn config(&self) -> &DatabaseConfig {
        &self.config
    }

    /// The engine selected at startup.
    pub fn backend(&self) -> StorageBackend {
        self.config.backend
    }

    /// The `Database engine = %s` startup report
    /// (`dbapp.cpp:427`).
    pub fn engine_report(&self) -> String {
        self.config.backend.describe()
    }

    /// `DBApp::initDatabase` (`dbapp.cpp:429-440`): the report runs first,
    /// then `DatabaseEngineCreator::createInstance` builds the configured
    /// engine. Only the linked engines answer — a `<db><type>` no creator
    /// answers to fails the startup with the configured string. The
    /// def map is the engine's index face (`XMLDatabase` builds its
    /// name/id maps over it).
    pub fn create_engine(
        &self,
        defs: EntityDescriptionMap,
    ) -> Result<Box<dyn EntityStorage>, DbError> {
        create_instance(DatabaseEngineData {
            config: self.config.clone(),
            defs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_reports_the_configured_backend() {
        // Acceptance (BW-09-06-01): the DBApp reports which storage backend
        // it is using at startup.
        let app = DbApp::init_from_type_name("postgresql").unwrap();
        assert_eq!(app.backend(), StorageBackend::PostgreSql);
        assert_eq!(app.engine_report(), "Database engine = postgresql");
        assert_eq!(
            app.config().postgres.database,
            db::config::PostgresConnection::default().database
        );
    }

    #[test]
    fn default_config_reports_xml() {
        let app = DbApp::init(DatabaseConfig::default());
        assert_eq!(app.engine_report(), "Database engine = xml");
    }

    #[test]
    fn unknown_type_fails_the_startup() {
        let err = DbApp::init_from_type_name("db2").unwrap_err();
        assert_eq!(err, DbError::UnknownBackend("db2".to_string()));
        assert_eq!(err.to_string(), "Failed to create database of type: db2");
    }

    #[test]
    fn the_startup_builds_the_engine_it_reports() {
        // initDatabase: the selected engine is the one the app runs on —
        // the built engine serves the storage contract with no server
        // behind it (the XML engine is the in-process default).
        let app = DbApp::init_from_type_name("xml").unwrap();
        let engine = app.create_engine(EntityDescriptionMap::default()).unwrap();
        assert_eq!(engine.all_entities(), Ok(Vec::new()));
    }

    #[test]
    fn an_unlinked_engine_fails_the_startup() {
        // No mysql engine is linked in this build: the engine creation
        // fails with the configured string while the xml engine still
        // starts (each backend enables on its own).
        let err = DbApp::init_from_type_name("mysql")
            .unwrap()
            .create_engine(EntityDescriptionMap::default())
            .err()
            .unwrap();
        assert_eq!(err, DbError::UnknownBackend("mysql".to_owned()));
        assert!(DbApp::init_from_type_name("xml").is_ok());
    }
}
