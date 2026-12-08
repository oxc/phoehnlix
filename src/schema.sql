-- Schema as created by the Kotlin version (Exposed). Applied at startup; must stay compatible.
CREATE TABLE IF NOT EXISTS Users (id INTEGER PRIMARY KEY AUTOINCREMENT);
CREATE TABLE IF NOT EXISTS GoogleAccounts (user_id INT NOT NULL PRIMARY KEY, google_id VARCHAR(255) NOT NULL, access_token VARCHAR(2048) NOT NULL, expires_at TEXT NOT NULL, refresh_token VARCHAR(512) NULL, sync_fit BOOLEAN NOT NULL, CONSTRAINT fk_GoogleAccounts_user_id__id FOREIGN KEY (user_id) REFERENCES Users(id) ON DELETE CASCADE ON UPDATE CASCADE);
CREATE UNIQUE INDEX IF NOT EXISTS GoogleAccounts_google_id ON GoogleAccounts (google_id);
CREATE TABLE IF NOT EXISTS Profiles (user_id INT NOT NULL PRIMARY KEY, "name" VARCHAR(255) NOT NULL, sex INT NOT NULL, birthday DATE NOT NULL, height INT NOT NULL, activity_level INT NOT NULL, target_weight DOUBLE PRECISION NULL, CONSTRAINT fk_Profiles_user_id__id FOREIGN KEY (user_id) REFERENCES Users(id) ON DELETE RESTRICT ON UPDATE CASCADE);
CREATE TABLE IF NOT EXISTS Scales (id INTEGER PRIMARY KEY AUTOINCREMENT, serial VARBINARY(12) NOT NULL);
CREATE UNIQUE INDEX IF NOT EXISTS Scales_serial ON Scales (serial);
CREATE TABLE IF NOT EXISTS ProfileScales (profile_id INT NOT NULL, scale_id INT NOT NULL, CONSTRAINT pk_ProfileScales PRIMARY KEY (profile_id, scale_id), CONSTRAINT fk_ProfileScales_profile_id__user_id FOREIGN KEY (profile_id) REFERENCES Profiles(user_id) ON DELETE RESTRICT ON UPDATE RESTRICT, CONSTRAINT fk_ProfileScales_scale_id__id FOREIGN KEY (scale_id) REFERENCES Scales(id) ON DELETE RESTRICT ON UPDATE RESTRICT);
CREATE TABLE IF NOT EXISTS Measurements (id INTEGER PRIMARY KEY AUTOINCREMENT, scale_id INT NULL, "timestamp" TEXT NOT NULL, weight DOUBLE PRECISION NOT NULL, imp50 DOUBLE PRECISION NULL, imp5 DOUBLE PRECISION NULL, body_fat DOUBLE PRECISION NULL, body_water DOUBLE PRECISION NULL, muscle_mass DOUBLE PRECISION NULL, bmi DOUBLE PRECISION NULL, metabolic_rate DOUBLE PRECISION NULL, profile_id INT NULL, sex INT NULL, age DOUBLE PRECISION NULL, height INT NULL, activity_level INT NULL, notes TEXT NULL, CONSTRAINT fk_Measurements_scale_id__id FOREIGN KEY (scale_id) REFERENCES Scales(id) ON DELETE RESTRICT ON UPDATE CASCADE, CONSTRAINT fk_Measurements_profile_id__user_id FOREIGN KEY (profile_id) REFERENCES Profiles(user_id) ON DELETE CASCADE ON UPDATE CASCADE);
CREATE UNIQUE INDEX IF NOT EXISTS Measurements_scale_id_timestamp_weight ON Measurements (scale_id, "timestamp", weight);
CREATE INDEX IF NOT EXISTS Measurements_profile_id_timestamp ON Measurements (profile_id, "timestamp");

-- Added by the Rust version; the Kotlin version ignores these tables. Times are UTC TEXT
-- in the same format as Measurements.timestamp.
-- The random WebAuthn user handle of a user, stored in their passkeys.
CREATE TABLE IF NOT EXISTS WebauthnUsers (user_id INT NOT NULL PRIMARY KEY, handle BLOB NOT NULL UNIQUE, CONSTRAINT fk_WebauthnUsers_user_id FOREIGN KEY (user_id) REFERENCES Users(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS Passkeys (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INT NOT NULL, credential_id BLOB NOT NULL UNIQUE, passkey TEXT NOT NULL, name TEXT NOT NULL, created_at TEXT NOT NULL, last_used_at TEXT NULL, CONSTRAINT fk_Passkeys_user_id FOREIGN KEY (user_id) REFERENCES Users(id) ON DELETE CASCADE);
-- Tokens are stored as SHA-256 hashes, so a database copy does not contain usable logins.
CREATE TABLE IF NOT EXISTS Sessions (token_hash BLOB NOT NULL PRIMARY KEY, user_id INT NOT NULL, created_at TEXT NOT NULL, expires_at TEXT NOT NULL, CONSTRAINT fk_Sessions_user_id FOREIGN KEY (user_id) REFERENCES Users(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS Invites (token_hash BLOB NOT NULL PRIMARY KEY, user_id INT NOT NULL, expires_at TEXT NOT NULL, CONSTRAINT fk_Invites_user_id FOREIGN KEY (user_id) REFERENCES Users(id) ON DELETE CASCADE);
-- Web Push: the server's VAPID key pair (one row, created on first start), and the devices
-- that asked to be notified about new readings. Keys are base64url as the browser sends them.
CREATE TABLE IF NOT EXISTS PushKey (id INTEGER PRIMARY KEY CHECK (id = 1), private_key BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS PushSubscriptions (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INT NOT NULL, endpoint TEXT NOT NULL UNIQUE, p256dh TEXT NOT NULL, auth TEXT NOT NULL, created_at TEXT NOT NULL, CONSTRAINT fk_PushSubscriptions_user_id FOREIGN KEY (user_id) REFERENCES Users(id) ON DELETE CASCADE);
