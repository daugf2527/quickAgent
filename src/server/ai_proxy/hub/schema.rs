//! Atomic upgrade: every legacy identity stays isolated until its owner claims it.
use rusqlite::Connection;

pub(super) fn init(db: &mut Connection) -> rusqlite::Result<()> {
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version == 3 {
        return tx.commit();
    }
    if version == 2 {
        collaboration(&tx)?;
        return tx.commit();
    }
    if version != 0 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    tx.execute_batch("CREATE TABLE accounts(
        id TEXT PRIMARY KEY, name TEXT UNIQUE COLLATE NOCASE, salt TEXT, digest BLOB,
        legacy_hash BLOB UNIQUE, legacy_label TEXT);
      CREATE TABLE sessions(token_hash BLOB PRIMARY KEY, account TEXT NOT NULL REFERENCES accounts,
        kind TEXT NOT NULL, seen INTEGER NOT NULL, expires INTEGER NOT NULL);
      CREATE INDEX session_presence ON sessions(account,seen);
      CREATE TABLE rooms(id TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('direct','meeting')),
        owner TEXT NOT NULL REFERENCES accounts, other TEXT REFERENCES accounts,
        code TEXT UNIQUE, expires INTEGER, UNIQUE(owner,other),
        CHECK((kind='direct' AND owner<other AND other IS NOT NULL AND code IS NULL) OR
              (kind='meeting' AND other IS NULL AND code IS NOT NULL)));
      CREATE TABLE members(room TEXT REFERENCES rooms, account TEXT REFERENCES accounts,
        after_seq INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(room,account));
      CREATE INDEX member_rooms ON members(account,room);
      CREATE TABLE invites(room TEXT REFERENCES rooms, account TEXT REFERENCES accounts,
        PRIMARY KEY(room,account));
      CREATE TABLE posts(seq INTEGER PRIMARY KEY AUTOINCREMENT, room TEXT NOT NULL REFERENCES rooms,
        sender TEXT NOT NULL REFERENCES accounts, client_id TEXT NOT NULL, kind TEXT NOT NULL,
        body TEXT NOT NULL, created INTEGER NOT NULL, UNIQUE(sender,client_id));
      CREATE INDEX room_history ON posts(room,seq);")?;
    let legacy: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='devices')",
        [],
        |row| row.get(0),
    )?;
    if legacy {
        tx.execute_batch("INSERT INTO accounts(id,legacy_hash,legacy_label) SELECT id,token_hash,name FROM devices;
          INSERT INTO rooms(id,kind,owner,other)
            SELECT 'dm:'||owner||':'||peer,'direct',owner,peer FROM contacts WHERE owner<peer;
          INSERT INTO members(room,account) SELECT id,owner FROM rooms UNION ALL SELECT id,other FROM rooms;
          INSERT INTO posts(seq,room,sender,client_id,kind,body,created)
            SELECT seq,'dm:'||min(sender,recipient)||':'||max(sender,recipient),sender,client_id,kind,body,created FROM mail;
          DROP TABLE mail; DROP TABLE contacts; DROP TABLE devices;")?;
    }
    collaboration(&tx)?;
    tx.commit()
}

fn collaboration(tx: &Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "ALTER TABLE rooms ADD COLUMN project TEXT;
      CREATE TABLE agents(id TEXT PRIMARY KEY, room TEXT NOT NULL, owner TEXT NOT NULL,
        name TEXT NOT NULL COLLATE NOCASE, enabled INTEGER NOT NULL DEFAULT 1,
        FOREIGN KEY(room,owner) REFERENCES members(room,account), UNIQUE(room,name));
      CREATE UNIQUE INDEX one_agent_per_member ON agents(room,owner) WHERE enabled=1;
      ALTER TABLE posts ADD COLUMN agent TEXT REFERENCES agents;
      PRAGMA user_version=3;",
    )
}
