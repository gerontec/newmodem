-- One row per valid packet of a light aircraft on 868 MHz.
CREATE TABLE IF NOT EXISTS lora_airplain (
  id               BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  ts               DATETIME(3) NOT NULL COMMENT 'received, local time',
  -- receiver
  mhz              DECIMAL(6,3) NOT NULL,
  rssi_dbm         SMALLINT NOT NULL,
  -- from the packet; FLARM: only the address, the rest is encrypted
  system           VARCHAR(8) NOT NULL COMMENT 'FLARM, FANET, ADS-L or OGN',
  address          CHAR(6) NOT NULL,
  addr_type        TINYINT UNSIGNED COMMENT 'ADS-L: 5 ICAO, 6 FLARM, 7 OGN, 8 FANET; OGN: 0 random, 1 ICAO, 2 FLARM, 3 OGN',
  kind             VARCHAR(20) COMMENT 'type of aircraft, from the packet or else from public data',
  lat              DECIMAL(9,6),
  lon              DECIMAL(9,6),
  alt_m            INT,
  speed_kmh        DECIMAL(6,1),
  track_deg        DECIMAL(5,1),
  climb_ms         DECIMAL(5,2),
  turn_dps         DECIMAL(5,1),
  baro_diff_m      SMALLINT COMMENT 'pressure height minus satellite height',
  sent_s           DECIMAL(5,2) COMMENT 'time in the packet: ADS-L 0 to 15 s, OGN second of the minute',
  relay            TINYINT UNSIGNED,
  flight_state     TINYINT UNSIGNED COMMENT '1 ground, 2 airborne',
  emergency        TINYINT UNSIGNED COMMENT 'ADS-L: 1 = none; FANET: 12 technician, 13 medical help, 14 and 15 distress',
  stealth          TINYINT UNSIGNED COMMENT '1: the pilot does not want to be shown',
  fix_quality      TINYINT UNSIGNED,
  fix_mode         TINYINT UNSIGNED,
  dop              DECIMAL(4,1),
  source_integrity TINYINT UNSIGNED,
  design_assurance TINYINT UNSIGNED,
  navig_integrity  TINYINT UNSIGNED,
  horiz_accuracy   TINYINT UNSIGNED,
  vert_accuracy    TINYINT UNSIGNED,
  vel_accuracy     TINYINT UNSIGNED,
  spoofing         TINYINT UNSIGNED,
  -- comparison with public flight data, at the time of the packet
  net_source       VARCHAR(10) COMMENT 'OGN or adsb.lol',
  net_name         VARCHAR(20) COMMENT 'registration',
  net_model        VARCHAR(20),
  net_lat          DECIMAL(9,6),
  net_lon          DECIMAL(9,6),
  net_alt_m        INT,
  net_dt_s         DECIMAL(5,1) COMMENT 'time between packet and public report',
  dist_km          DECIMAL(6,2) COMMENT 'from the receiver, from the packet or else from public data',
  bearing_deg      SMALLINT,
  diff_m           INT COMMENT 'position in the packet against public data',
  KEY (ts), KEY (address, ts)
);

-- Coverage: once a minute, every flying aircraft that the Open Glider Network hears on
-- 868 MHz within 100 km, and whether we heard it too.
CREATE TABLE IF NOT EXISTS lora_airplain_sky (
  ts          DATETIME NOT NULL,
  alt_m       INT NOT NULL,
  dist_km     DECIMAL(6,2) NOT NULL,
  bearing_deg SMALLINT NOT NULL,
  heard       TINYINT NOT NULL,
  rssi_dbm    SMALLINT COMMENT 'strongest packet in this minute',
  address     CHAR(6) COMMENT 'NULL in rows before 2026-12-31',
  KEY (ts), KEY address (address, ts)
);
-- Tables from before the column existed
ALTER TABLE lora_airplain_sky
  ADD COLUMN IF NOT EXISTS address CHAR(6) COMMENT 'NULL in rows before 2026-12-31',
  ADD KEY IF NOT EXISTS address (address, ts);

-- Aircraft in the public data that send on 1090 MHz (ADS-B), mostly jets: one row per
-- flight within 100 km, with the point closest to the receiver. Not for the coverage.
CREATE TABLE IF NOT EXISTS lora_airplain_flight (
  id          BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  address     CHAR(6) NOT NULL,
  name        VARCHAR(20) COMMENT 'registration or flight number',
  model       VARCHAR(20),
  kind        VARCHAR(20),
  first_at    DATETIME NOT NULL COMMENT 'local time',
  last_at     DATETIME NOT NULL COMMENT 'a gap of 30 minutes starts a new flight',
  min_at      DATETIME NOT NULL COMMENT 'closest to the receiver',
  min_km      DECIMAL(6,2) NOT NULL COMMENT 'over the ground, between two reports on a straight line',
  min_alt_m   INT NOT NULL,
  min_dir_deg SMALLINT NOT NULL,
  KEY (address, last_at), KEY (min_at), KEY (last_at)
);

ALTER TABLE lora_airplain_flight ADD COLUMN IF NOT EXISTS flight VARCHAR(8) COMMENT 'callsign' AFTER address, MODIFY model VARCHAR(40);

-- Decoder for the addresses and callsigns on 1090 MHz, filled by register.py.
CREATE TABLE IF NOT EXISTS lora_airplain_register (
  address      CHAR(6) PRIMARY KEY,
  registration VARCHAR(20),
  model        VARCHAR(40),
  hidden       TINYINT NOT NULL COMMENT '1: the owner asked not to be shown (LADD, PIA)',
  owner        VARCHAR(230) CHARACTER SET utf8mb4 COMMENT 'from the public register, mostly USA; only here, not in the API'
) CHARACTER SET ascii;
ALTER TABLE lora_airplain_register ADD COLUMN IF NOT EXISTS owner VARCHAR(230) CHARACTER SET utf8mb4 COMMENT 'from the public register, mostly USA; only here, not in the API';
CREATE TABLE IF NOT EXISTS lora_airplain_operator (
  code    CHAR(3) PRIMARY KEY COMMENT 'first three letters of the callsign',
  name    VARCHAR(80),
  country VARCHAR(40)
);

-- FLARM flights within 5 km, from the public data of OGN, also when we did not hear them.
CREATE TABLE IF NOT EXISTS lora_airplain_flarm (
  id          BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  address     CHAR(6) NOT NULL,
  name        VARCHAR(20) COMMENT 'registration',
  model       VARCHAR(20),
  kind        VARCHAR(20),
  first_at    DATETIME NOT NULL COMMENT 'local time; up to 150 s before it came within 5 km',
  last_at     DATETIME NOT NULL COMMENT 'a gap of 30 minutes starts a new flight',
  min_at      DATETIME NOT NULL COMMENT 'closest to the receiver',
  min_km      DECIMAL(6,2) NOT NULL COMMENT 'over the ground, between two reports on a straight line',
  min_alt_m   INT NOT NULL,
  min_dir_deg SMALLINT NOT NULL,
  missing     TINYINT NOT NULL DEFAULT 1 COMMENT '1: no packet received by us from first_at to last_at, 1 minute more on both sides',
  KEY (address, last_at), KEY (min_at), KEY (last_at)
);

-- Summaries of finished days, kept for good. Single rows are deleted after 360 days (condense.sql).
CREATE TABLE IF NOT EXISTS lora_airplain_day (
  day          DATE NOT NULL,
  system       VARCHAR(8) NOT NULL,
  address      CHAR(6) NOT NULL,
  name         VARCHAR(20) COMMENT 'registration',
  model        VARCHAR(20),
  kind         VARCHAR(20),
  packets      INT UNSIGNED NOT NULL,
  first_at     TIME NOT NULL,
  last_at      TIME NOT NULL,
  rssi_min_dbm SMALLINT NOT NULL,
  rssi_avg_dbm SMALLINT NOT NULL,
  rssi_max_dbm SMALLINT NOT NULL,
  dist_min_km  DECIMAL(6,2),
  dist_max_km  DECIMAL(6,2),
  alt_min_m    INT,
  alt_max_m    INT,
  emergency    TINYINT COMMENT '1: a FANET packet with a call for help',
  PRIMARY KEY (day, system, address), KEY (address)
);
CREATE TABLE IF NOT EXISTS lora_airplain_sky_day (
  day      DATE NOT NULL,
  high     TINYINT NOT NULL COMMENT '1: above 2000 m',
  dir      TINYINT UNSIGNED NOT NULL COMMENT 'direction in steps of 10 degrees',
  ring     TINYINT UNSIGNED NOT NULL COMMENT 'distance in steps of 10 km',
  minutes  INT UNSIGNED NOT NULL COMMENT 'aircraft minutes in the air',
  heard    INT UNSIGNED NOT NULL COMMENT 'of these, heard by us',
  rssi_max SMALLINT,
  diff_sum DOUBLE COMMENT 'sum over the heard minutes: level minus level in free space, dB',
  far_km   DECIMAL(6,2) COMMENT 'farthest packet',
  PRIMARY KEY (day, high, dir, ring)
);
-- Summaries, and the single rows of the days that have none yet.
-- Free space, 25 mW ERP, antenna without gain: 16 dBm - 91.2 dB - 20 log(km)
CREATE OR REPLACE VIEW lora_airplain_reception AS
SELECT day, high, dir, ring, minutes, heard, rssi_max, diff_sum, far_km FROM lora_airplain_sky_day
UNION ALL
SELECT DATE(ts), alt_m >= 2000, FLOOR(bearing_deg/10) MOD 36, FLOOR(dist_km/10), 1, heard, rssi_dbm,
       rssi_dbm - (-75 - 20*LOG10(SQRT(POW(GREATEST(dist_km,0.5),2) + POW(alt_m/1000,2)))), NULL
FROM lora_airplain_sky WHERE dist_km < 100 AND ts >= COALESCE((SELECT MAX(day) + INTERVAL 1 DAY FROM lora_airplain_sky_day), '2000-01-01')
UNION ALL
SELECT DATE(ts), COALESCE(alt_m,net_alt_m) >= 2000, FLOOR(bearing_deg/10) MOD 36, LEAST(FLOOR(dist_km/10),9), 0, 0, NULL, NULL, dist_km
FROM lora_airplain WHERE dist_km IS NOT NULL AND COALESCE(alt_m,net_alt_m) IS NOT NULL
  AND ts >= COALESCE((SELECT MAX(day) + INTERVAL 1 DAY FROM lora_airplain_sky_day), '2000-01-01');
