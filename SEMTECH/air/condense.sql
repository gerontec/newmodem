-- Once an hour: summarise the finished days, then delete single rows after 360 days.
-- One transaction: a row is only deleted when its day has been summarised.
START TRANSACTION;
SET @from = COALESCE((SELECT MAX(day) + INTERVAL 1 DAY FROM lora_airplain_sky_day), '2000-01-01');
SET @until = DATE(NOW() - INTERVAL 10 MINUTE); -- public data arrives some minutes later

REPLACE INTO lora_airplain_day
SELECT DATE(ts), system, address, MAX(net_name), MAX(net_model), MAX(kind), COUNT(*), TIME(MIN(ts)), TIME(MAX(ts)),
       MIN(rssi_dbm), ROUND(AVG(rssi_dbm)), MAX(rssi_dbm), MIN(dist_km), MAX(dist_km),
       MIN(COALESCE(alt_m, net_alt_m)), MAX(COALESCE(alt_m, net_alt_m)), MAX(emergency >= 12 AND system = 'FANET')
FROM lora_airplain WHERE ts >= @from AND ts < @until AND COALESCE(stealth, 0) = 0 GROUP BY 1, 2, 3;

INSERT INTO lora_airplain_sky_day
SELECT day, high, dir, ring, SUM(minutes), SUM(heard), MAX(rssi_max), SUM(diff_sum), MAX(far_km)
FROM lora_airplain_reception WHERE day >= @from AND day < @until GROUP BY 1, 2, 3, 4;

DELETE FROM lora_airplain WHERE ts < LEAST(@until, CURDATE() - INTERVAL 360 DAY);
DELETE FROM lora_airplain_sky WHERE ts < LEAST(@until, CURDATE() - INTERVAL 360 DAY);
DELETE FROM lora_airplain_flight WHERE last_at < CURDATE() - INTERVAL 360 DAY;
DELETE FROM lora_airplain_flarm WHERE last_at < CURDATE() - INTERVAL 360 DAY;
COMMIT;
