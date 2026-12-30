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
-- 868 MHz within 100 km, and whether we heard it too. Without addresses.
CREATE TABLE IF NOT EXISTS lora_airplain_sky (
  ts          DATETIME NOT NULL,
  alt_m       INT NOT NULL,
  dist_km     DECIMAL(6,2) NOT NULL,
  bearing_deg SMALLINT NOT NULL,
  heard       TINYINT NOT NULL,
  rssi_dbm    SMALLINT COMMENT 'strongest packet in this minute',
  KEY (ts)
);
