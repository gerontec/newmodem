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
  net_source       VARCHAR(10) COMMENT 'OGN, adsb.fi or adsb.lol',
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
  owner        VARCHAR(230) CHARACTER SET utf8mb4 COMMENT 'from the public register, mostly USA'
) CHARACTER SET ascii;
ALTER TABLE lora_airplain_register ADD COLUMN IF NOT EXISTS owner VARCHAR(230) CHARACTER SET utf8mb4 COMMENT 'from the public register, mostly USA';
CREATE TABLE IF NOT EXISTS lora_airplain_operator (
  code    CHAR(3) PRIMARY KEY COMMENT 'first three letters of the callsign',
  name    VARCHAR(80),
  country VARCHAR(40)
);

-- FLARM flights within 11 km, from the public data of OGN, also when we did not hear them.
CREATE TABLE IF NOT EXISTS lora_airplain_flarm (
  id          BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  address     CHAR(6) NOT NULL,
  name        VARCHAR(20) COMMENT 'registration',
  model       VARCHAR(20),
  kind        VARCHAR(20),
  first_at    DATETIME NOT NULL COMMENT 'local time; first report within 11 km',
  last_at     DATETIME NOT NULL COMMENT 'a gap of 5 minutes starts a new pass',
  min_at      DATETIME NOT NULL COMMENT 'closest to the receiver',
  min_km      DECIMAL(6,2) NOT NULL COMMENT 'over the ground, between two reports on a straight line',
  min_alt_m   INT NOT NULL,
  min_dir_deg SMALLINT NOT NULL,
  missing     TINYINT NOT NULL DEFAULT 1 COMMENT '1: no packet received by us from first_at to last_at, 1 minute more on both sides',
  minutes       SMALLINT NOT NULL DEFAULT 0 COMMENT 'rows in lora_airplain_sky within 11 km',
  minutes_heard SMALLINT NOT NULL DEFAULT 0 COMMENT 'of these, heard by us',
  KEY (address, last_at), KEY (min_at), KEY (last_at)
);
-- Tables from before the columns existed
ALTER TABLE lora_airplain_flarm
  ADD COLUMN IF NOT EXISTS minutes       SMALLINT NOT NULL DEFAULT 0 COMMENT 'rows in lora_airplain_sky within 11 km',
  ADD COLUMN IF NOT EXISTS minutes_heard SMALLINT NOT NULL DEFAULT 0 COMMENT 'of these, heard by us';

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

-- For the report: flights within 25 km since 2027, from OGN and our own receiver. One row per flight and
-- radio system, and one more with system ALL, because some aircraft send with several systems.
CREATE TABLE IF NOT EXISTS lora_airplain_report (
  id        BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  system    VARCHAR(12) NOT NULL COMMENT 'ADS-B (1090 MHz), FLARM, ADS-L, OGN, FANET, PilotAware; ALL: each flight once',
  address   CHAR(6) NOT NULL,
  first_at  DATETIME NOT NULL COMMENT 'local time; the month of this time counts',
  last_at   DATETIME NOT NULL COMMENT 'a gap of 30 minutes starts a new flight',
  min_km    DECIMAL(6,2) NOT NULL COMMENT 'closest to the receiver, over the ground',
  track_deg SMALLINT COMMENT 'direction of flight at the closest point',
  dir_deg   SMALLINT NOT NULL COMMENT 'direction from the receiver to the closest point',
  KEY (address, system, last_at), KEY (first_at), KEY (last_at)
);
-- Counts of the months, kept for good (condense.sql).
CREATE TABLE IF NOT EXISTS lora_airplain_month (
  month   DATE NOT NULL,
  system  VARCHAR(12) NOT NULL,
  heading TINYINT NOT NULL COMMENT 'direction of flight: 0 north, 1 east, 2 south, 3 west, 9 unknown',
  side    TINYINT NOT NULL COMMENT 'closest point seen from the receiver: 0 north, 1 east, 2 south, 3 west',
  flights INT UNSIGNED NOT NULL,
  PRIMARY KEY (month, system, heading, side)
);

-- Military flights, reported on their own. Ranges of military addresses from readsb (isMilRange in aircraft.c, GPL)
-- and NATO (AWACS). The register marks more single aircraft; for these the block of the country tells the country.
-- Made again at every start.
CREATE OR REPLACE TABLE lora_airplain_military_range (
  first    INT UNSIGNED NOT NULL,
  last     INT UNSIGNED NOT NULL,
  country  CHAR(2) NOT NULL COMMENT 'ISO 3166; XN: NATO',
  military TINYINT NOT NULL COMMENT '1: all addresses are military; 0: block of the country',
  PRIMARY KEY (first, last)
);
INSERT INTO lora_airplain_military_range VALUES
  (0xADF7C8, 0xAFFFFF, 'US', 1),
  (0x010070, 0x01008F, 'EG', 1),
  (0x0A4000, 0x0A4FFF, 'DZ', 1),
  (0x33FF00, 0x33FFFF, 'IT', 1),
  (0x350000, 0x37FFFF, 'ES', 1),
  (0x3AA000, 0x3AFFFF, 'FR', 1),
  (0x3B7000, 0x3BFFFF, 'FR', 1),
  (0x3EA000, 0x3EBFFF, 'DE', 1),
  (0x3F4000, 0x3FBFFF, 'DE', 1),
  (0x400000, 0x40003F, 'GB', 1),
  (0x43C000, 0x43CFFF, 'GB', 1),
  (0x444000, 0x446FFF, 'AT', 1),
  (0x44F000, 0x44FFFF, 'BE', 1),
  (0x457000, 0x457FFF, 'BG', 1),
  (0x45F400, 0x45F4FF, 'DK', 1),
  (0x468000, 0x4683FF, 'GR', 1),
  (0x473C00, 0x473C0F, 'HU', 1),
  (0x478100, 0x4781FF, 'NO', 1),
  (0x480000, 0x480FFF, 'NL', 1),
  (0x48D800, 0x48D87F, 'PL', 1),
  (0x497C00, 0x497CFF, 'PT', 1),
  (0x498420, 0x49842F, 'CZ', 1),
  (0x4B7000, 0x4B7FFF, 'CH', 1),
  (0x4B8200, 0x4B82FF, 'TR', 1),
  (0x70C070, 0x70C07F, 'OM', 1),
  (0x710258, 0x71028F, 'SA', 1),
  (0x710380, 0x71039F, 'SA', 1),
  (0x738A00, 0x738AFF, 'IL', 1),
  (0x7CF800, 0x7CFAFF, 'AU', 1),
  (0x800200, 0x8002FF, 'IN', 1),
  (0xC20000, 0xC3FFFF, 'CA', 1),
  (0xE40000, 0xE41FFF, 'BR', 1),
  (0x4D03C0, 0x4D03FF, 'XN', 1),
  (0x3C0000, 0x3FFFFF, 'DE', 0),
  (0x440000, 0x447FFF, 'AT', 0),
  (0x4B0000, 0x4B7FFF, 'CH', 0),
  (0x300000, 0x33FFFF, 'IT', 0),
  (0x380000, 0x3BFFFF, 'FR', 0),
  (0x340000, 0x37FFFF, 'ES', 0),
  (0x400000, 0x43FFFF, 'GB', 0),
  (0x448000, 0x44FFFF, 'BE', 0),
  (0x450000, 0x457FFF, 'BG', 0),
  (0x458000, 0x45FFFF, 'DK', 0),
  (0x460000, 0x467FFF, 'FI', 0),
  (0x468000, 0x46FFFF, 'GR', 0),
  (0x470000, 0x477FFF, 'HU', 0),
  (0x478000, 0x47FFFF, 'NO', 0),
  (0x480000, 0x487FFF, 'NL', 0),
  (0x488000, 0x48FFFF, 'PL', 0),
  (0x490000, 0x497FFF, 'PT', 0),
  (0x498000, 0x49FFFF, 'CZ', 0),
  (0x4A0000, 0x4A7FFF, 'RO', 0),
  (0x4A8000, 0x4AFFFF, 'SE', 0),
  (0x4B8000, 0x4BFFFF, 'TR', 0),
  (0x4C0000, 0x4C7FFF, 'RS', 0),
  (0x4CA000, 0x4CAFFF, 'IE', 0),
  (0x4CC000, 0x4CCFFF, 'IS', 0),
  (0x4D0000, 0x4D03FF, 'LU', 0),
  (0x4D2000, 0x4D2FFF, 'MT', 0),
  (0x501C00, 0x501FFF, 'HR', 0),
  (0x505C00, 0x505FFF, 'SK', 0),
  (0x506C00, 0x506FFF, 'SI', 0),
  (0xA00000, 0xAFFFFF, 'US', 0);
ALTER TABLE lora_airplain_register ADD COLUMN IF NOT EXISTS military TINYINT NOT NULL DEFAULT 0 COMMENT '1: marked as military in tar1090-db';
ALTER TABLE lora_airplain_flight ADD COLUMN IF NOT EXISTS military CHAR(2), MODIFY military CHAR(2) COMMENT 'country of a military aircraft, XN: NATO, ZZ: unknown; XS: state aircraft with a civil registration; NULL: neither';
-- Counts of the months with 1090 MHz, kept for good (condense.sql).
CREATE TABLE IF NOT EXISTS lora_airplain_military_month (
  month   DATE NOT NULL,
  country CHAR(3) NOT NULL COMMENT 'as in lora_airplain_flight; ALL: all flights, civil ones too, to compare',
  km25    INT UNSIGNED NOT NULL COMMENT 'flights that came within 25 km',
  km100   INT UNSIGNED NOT NULL,
  PRIMARY KEY (month, country)
);
ALTER TABLE lora_airplain_flight ADD COLUMN IF NOT EXISTS mlat TINYINT COMMENT '1: never sent its position, calculated by the network (MLAT)';
ALTER TABLE lora_airplain_military_month ADD COLUMN IF NOT EXISTS km100_mlat INT UNSIGNED NOT NULL DEFAULT 0 COMMENT 'of km100: never sent their position';
-- Sample from the archive of adsb.lol, one Wednesday a month since July 2023 (military_sample.py), kept for good.
-- Days are UTC days. Not part of the months above: other source, single days.
CREATE TABLE IF NOT EXISTS lora_airplain_sample (
  day       DATE NOT NULL,
  region    VARCHAR(10) NOT NULL COMMENT 'south: 47.3-50.0 N, 7.5-13.8 E; lenggries: within 100 km of the receiver, partly in south too',
  grp       VARCHAR(10) NOT NULL COMMENT 'civil, military or government',
  flights   INT UNSIGNED NOT NULL COMMENT 'at least 3 reports, a gap of 30 minutes starts a new flight',
  high      INT UNSIGNED NOT NULL COMMENT 'the same, only reports above 3000 m',
  adsb      INT UNSIGNED NOT NULL COMMENT 'the same, only positions sent by the aircraft',
  adsb_high INT UNSIGNED NOT NULL COMMENT 'both limits',
  PRIMARY KEY (day, region, grp)
) COMMENT 'adsb.lol archive (ODbL)';
-- The military and government aircraft of the sample, one by one.
CREATE TABLE IF NOT EXISTS lora_airplain_sample_aircraft (
  day       DATE NOT NULL,
  region    VARCHAR(10) NOT NULL,
  address   CHAR(6) NOT NULL,
  country   CHAR(2) NOT NULL COMMENT 'as military in lora_airplain_flight; XS: government',
  flights   INT UNSIGNED NOT NULL,
  high      INT UNSIGNED NOT NULL,
  adsb      INT UNSIGNED NOT NULL,
  adsb_high INT UNSIGNED NOT NULL,
  PRIMARY KEY (day, region, address), KEY (address), KEY (country, day)
) COMMENT 'adsb.lol archive (ODbL)';
ALTER TABLE lora_airplain_flight ADD COLUMN IF NOT EXISTS archive TINYINT NOT NULL DEFAULT 0 COMMENT '1: from the archive of adsb.lol (military_sample.py), single days since July 2023; kept for good, not in the counts of the months';
ALTER TABLE lora_airplain_report ADD COLUMN IF NOT EXISTS archive TINYINT NOT NULL DEFAULT 0 COMMENT '1: from the archive of adsb.lol (military_sample.py), single days since July 2023; kept for good, not in the counts of the months';
-- All flights over southern Germany (47.3-50.0 N, 7.5-13.8 E) on all days of 2026, from the archive of adsb.lol
-- (military_sample.py all). Registration and model: lora_airplain_register. Kept for good.
CREATE TABLE IF NOT EXISTS lora_airplain_south (
  id        BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  day       DATE NOT NULL COMMENT 'UTC day of the archive',
  address   CHAR(6) CHARACTER SET ascii NOT NULL,
  flight    VARCHAR(8) CHARACTER SET ascii COMMENT 'callsign; NULL if unknown or if the owner asked not to be shown',
  kind      VARCHAR(20) CHARACTER SET ascii,
  military  CHAR(2) CHARACTER SET ascii COMMENT 'as in lora_airplain_flight; XS: government; NULL: civil',
  mlat      TINYINT NOT NULL COMMENT '1: never sent its position, calculated by the network',
  first_at  DATETIME NOT NULL COMMENT 'local time; first report in the region',
  last_at   DATETIME NOT NULL COMMENT 'a gap of 30 minutes starts a new flight',
  lat_first DECIMAL(6,3) NOT NULL, lon_first DECIMAL(6,3) NOT NULL,
  lat_last  DECIMAL(6,3) NOT NULL, lon_last DECIMAL(6,3) NOT NULL,
  alt_min_m INT NOT NULL,
  alt_max_m INT NOT NULL,
  min_km    DECIMAL(6,2) NOT NULL COMMENT 'closest report to the receiver in Lenggries, over the ground',
  part      TINYINT NOT NULL DEFAULT 0 COMMENT '1: goes on from the UTC day before; count flights with part=0',
  KEY (day, military), KEY (address, first_at), KEY (first_at), KEY (military, day)
) COMMENT 'adsb.lol archive (ODbL)';
