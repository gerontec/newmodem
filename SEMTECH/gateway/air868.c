/* air868: FLARM, ADS-L and OGN packets on 868.2 and 868.4 MHz with the FSK
 * receiver of an SX1302 LoRaWAN gateway. Receive only.
 *
 * The concentrator must have been started before with radio B on 868.5 MHz (see
 * air868.sh). The receiver looks for the last 24 of the 64 chips of a sync word:
 * it needs the time before that to settle. The checksum is tested later, by the
 * program in ../air.
 *
 * The LoRa receivers of the SX1302 keep working at the same time. With EUI and
 * HOST their packets go to a LoRaWAN server in the packet forwarder format of
 * Semtech, receive only: port 1700 gets those with a correct checksum, port 1702 all.
 *
 * All lines also go to port 1704 of that server, for the service in ../air.
 *
 * With "fanet", the LoRa service receiver is shared: in daylight it changes every
 * 3.9 s between its normal channel and FANET, the radio network of paragliders
 * (868.2 MHz, SF7, 250 kHz, sync word F1). At night it stays on its normal channel,
 * except with "fanet-always".
 *
 * Output, as from the Pico: PK name kHz dBm hex.   usage: air868 [EUI HOST [fanet|fanet-always]]
 */
#include <arpa/inet.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

/* From libsx1302hal.so, already on the gateway */
int lgw_connect(int com_type, const char *path);
int lgw_reg_w(uint16_t reg, int32_t value);
int lgw_reg_r(uint16_t reg, int32_t *value);
int lgw_mem_rb(uint16_t addr, uint8_t *data, uint16_t size, bool fifo);

enum {
    FSK_ENABLE = 13, NB_BYTES = 720,
    FREQ_MSB = 998, FREQ_LSB, CRC_IBM, DCFREE, CRC_EN, PKT_MODE, ADRS_COMP, PSIZE, BW_EXPO,
    INVERT_IQ, AUTO_AFC, RADIO_SELECT, RX_INVERT, RSSI_LENGTH, OSR_TOL, NODE, BROADCAST, PKT_LENGTH,
    TIMEOUT_MSB, TIMEOUT_LSB, BIT_RATE_MSB, BIT_RATE_LSB, PATTERN_7,
    IF_0 = 324, RADIOS = 340, SERVICE_IF = 846, SERVICE_RADIO = 848, SERVICE_BW = 900,
};
enum { LEN = 52, HEAD = 9, TAIL = 14, SERVICE = 8, FSK_MODEM = 17, CENTER = 868500000, DWELL_MS = 1300 };

/* The sync words without their first 16 bits */
static const struct { const char *name; uint8_t tail[6]; } KIND[] = {
    {"FLARM", {0xA5, 0xA9, 0x55, 0x66, 0x65, 0x96}},
    {"ADSL", {0x95, 0xA6, 0x9A, 0x65, 0xA9, 0x6A}},
    {"OGN", {0x55, 0xA5, 0x96, 0x99, 0x96, 0x5A}},
};
static const struct { int hz, kind; } PLAN[] = {
    {868200000, 0}, {868400000, 0}, {868200000, 1}, {868400000, 1}, {868200000, 2}, {868400000, 2},
};

/* The registers of the service receiver that differ, with their values for FANET.
 * Those for the normal channel are read from the chip at the start. */
enum { SERVICE_ENABLE = 15 };
static struct { int reg, fanet; int32_t normal; } SHARE[] = {
    {846, (-300000 * 32 / 15625) >> 8 & 0x1F, 0}, {847, (-300000 * 32 / 15625) & 0xFF, 0}, {848, 1, 0}, /* 868.2 MHz */
    {900, 5, 0}, {901, 7, 0}, {903, 0, 0},        /* bandwidth, spreading factor, low data rate */
    {932, 30 - 32, 0}, {933, 2, 0},               /* sync word F1; 5 bits with sign */
    {946, 6, 0}, {947, 0, 0},                     /* fine timing, as Semtech's library for SF7 */
    {955, 2416 >> 8, 0}, {956, 2416 & 0xFF, 0}, {957, 3, 0}, /* frequency to time drift */
};
enum { SHARED = sizeof SHARE / sizeof *SHARE };
static bool fanet;

static void share(bool on)
{
    if (on == fanet) return;
    lgw_reg_w(SERVICE_ENABLE, 0);
    for (int i = 0; i < SHARED; i++) lgw_reg_w(SHARE[i].reg, on ? SHARE[i].fanet : SHARE[i].normal);
    lgw_reg_w(SERVICE_ENABLE, 1);
    for (int i = 0; i < SHARED; i++) {
        int32_t v = -1, want = on ? SHARE[i].fanet : SHARE[i].normal;
        lgw_reg_r(SHARE[i].reg, &v);
        if (v != want) fprintf(stderr, "register %d is %d, not %d\n", SHARE[i].reg, (int)v, (int)want);
    }
    fanet = on;
}

/* Hours in UTC between which paragliders fly in central Europe, by month */
static bool flying_hours(void)
{
    static const uint8_t H[12][2] = {{7, 16}, {6, 17}, {5, 18}, {4, 19}, {3, 19}, {3, 20}, {3, 20}, {4, 19}, {4, 18}, {5, 17}, {6, 16}, {7, 16}};
    time_t now = time(NULL);
    struct tm *t = gmtime(&now);
    return t->tm_hour >= H[t->tm_mon][0] && t->tm_hour < H[t->tm_mon][1];
}

static long ms(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000L + t.tv_nsec / 1000000;
}

static int configure(void)
{
    static const int v[][2] = {
        {CRC_IBM, 0}, {DCFREE, 0}, {CRC_EN, 0}, {PKT_MODE, 0}, {ADRS_COMP, 0},
        {PSIZE, 2}, {BW_EXPO, 2 /* 250 kHz */}, {INVERT_IQ, 0}, {AUTO_AFC, 1}, {RADIO_SELECT, 1},
        {RX_INVERT, 0}, {RSSI_LENGTH, 4}, {OSR_TOL, 10}, {NODE, 0}, {BROADCAST, 0}, {PKT_LENGTH, LEN},
        {TIMEOUT_MSB, 0}, {TIMEOUT_LSB, 128}, {BIT_RATE_MSB, 320 >> 8}, {BIT_RATE_LSB, 320 & 255},
    };
    int err = 0;
    for (unsigned i = 0; i < sizeof v / sizeof *v; i++) {
        int32_t r = -1;
        err |= lgw_reg_w(v[i][0], v[i][1]);
        lgw_reg_r(v[i][0], &r);
        if (r != v[i][1]) { fprintf(stderr, "register %d is %d, not %d\n", v[i][0], (int)r, v[i][1]); err = -1; }
    }
    return err;
}

static void listen_to(int hz, int kind)
{
    int f = (int)((int64_t)(hz - CENTER) * 32 / 15625);
    lgw_reg_w(FSK_ENABLE, 0);
    lgw_reg_w(FREQ_MSB, f >> 8 & 0x1F);
    lgw_reg_w(FREQ_LSB, f & 0xFF);
    for (int i = 0; i < 8; i++) lgw_reg_w(PATTERN_7 + i, i < 3 ? KIND[kind].tail[3 + i] : 0);
    lgw_reg_w(FSK_ENABLE, 1);
}

static int sock = -1, received, passed, paragliders;
static uint8_t eui[8];
static struct sockaddr_in server;

static bool open_server(const char *id, const char *host)
{
    for (int i = 0; i < 8; i++) {
        unsigned v;
        if (sscanf(id + 2 * i, "%2x", &v) != 1) return false;
        eui[i] = v;
    }
    server.sin_family = AF_INET;
    sock = socket(AF_INET, SOCK_DGRAM, 0);
    return inet_pton(AF_INET, host, &server.sin_addr) == 1 && sock >= 0;
}

static void send_to(int port, const char *m, int n)
{
    server.sin_port = htons(port);
    if (sock >= 0) sendto(sock, m, n, 0, (struct sockaddr *)&server, sizeof server);
}

static FILE *out;

/* A line for people and for the service that evaluates the aircraft */
static void say(const char *format, ...)
{
    char m[640];
    va_list a;
    va_start(a, format);
    vsnprintf(m, sizeof m, format, a);
    va_end(a);
    fprintf(out, "%s\n", m);
    send_to(1704, m, strlen(m));
}

static void push(int port, const char *json)
{
    static uint16_t token;
    static char m[2048];
    token++;
    m[0] = 2; m[1] = token >> 8; m[2] = token; m[3] = 0; /* PUSH_DATA */
    memcpy(m + 4, eui, 8);
    int n = snprintf(m + 12, sizeof m - 12, "%s", json);
    if (n < (int)sizeof m - 12) send_to(port, m, 12 + n);
}

static void status(void)
{
    char t[32], json[256];
    time_t now = time(NULL);
    strftime(t, sizeof t, "%Y-%m-%d %H:%M:%S GMT", gmtime(&now));
    snprintf(json, sizeof json, "{\"stat\":{\"time\":\"%s\",\"rxnb\":%d,\"rxok\":%d,\"rxfw\":%d,\"ackr\":100.0,\"dwnb\":0,\"txnb\":0}}",
             t, received, passed, passed);
    push(1700, json);
    push(1702, json);
    received = passed = 0;
}

/* Frequency of a LoRa receiver in kHz, from the registers */
static double khz(int chan)
{
    int32_t hi, lo, radio;
    lgw_reg_r(chan == SERVICE ? SERVICE_IF : IF_0 + 2 * chan, &hi);
    lgw_reg_r((chan == SERVICE ? SERVICE_IF : IF_0 + 2 * chan) + 1, &lo);
    lgw_reg_r(chan == SERVICE ? SERVICE_RADIO : RADIOS, &radio);
    if (chan != SERVICE) radio = radio >> chan & 1;
    int f = (hi & 0x1F) << 8 | (lo & 0xFF);
    if (f & 0x1000) f -= 0x2000;
    return (radio ? 868500 : 867500) + f * 15.625 / 32;
}

/* p: a packet in the format of the SX1302 */
static void lora(const uint8_t *p)
{
    static const char B64[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    static const int BW[] = {0, 0, 0, 0, 125, 250, 500};
    int len = p[2], chan = p[3], sf = p[4] >> 4, cr = p[4] >> 1 & 7;
    const uint8_t *d = p + HEAD, *t = d + len;
    int crc = !(p[4] & 1) ? 0 : t[0] & 1 ? -1 : 1;
    int32_t bw = 4;
    char data[360], json[1024];
    if (chan > SERVICE || !len) return;
    if (chan == SERVICE) lgw_reg_r(SERVICE_BW, &bw);
    if (chan == SERVICE && sf == 7 && fanet) { /* not for the LoRaWAN server */
        char x[2 * 255 + 1];
        if (crc != 1) return;
        for (int i = 0; i < len; i++) sprintf(x + 2 * i, "%02X", d[i]);
        say("PK FANET 868200 %d %s", t[3] - 215, x);
        paragliders++;
        return;
    }
    int n = 0;
    for (int i = 0; i < len; i += 3) {
        uint32_t v = d[i] << 16 | (i + 1 < len ? d[i + 1] << 8 : 0) | (i + 2 < len ? d[i + 2] : 0);
        for (int k = 0; k < 4; k++) data[n++] = i + k > len ? '=' : B64[v >> (18 - 6 * k) & 63];
    }
    data[n] = 0;
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    uint32_t us = (uint32_t)now.tv_sec * 1000000u + now.tv_nsec / 1000;
    /* Channels are multiples of 25 kHz; the registers are up to 0.5 kHz off */
    double mhz = (int)(khz(chan) / 25 + 0.5) * 0.025;
    int rssi = t[3] - 215;
    double snr = (int8_t)t[1] / 4.0;
    snprintf(json, sizeof json, "{\"rxpk\":[{\"tmst\":%u,\"chan\":%d,\"rfch\":%d,\"freq\":%.6f,\"stat\":%d,\"modu\":\"LORA\","
             "\"datr\":\"SF%dBW%d\",\"codr\":\"4/%d\",\"rssi\":%d,\"lsnr\":%.1f,\"size\":%d,\"data\":\"%s\"}]}",
             us, chan, mhz >= 868, mhz, crc, sf, BW[bw > 6 ? 0 : bw], cr + 4, rssi, snr, len, data);
    say("LoRa %.3f MHz SF%dBW%d %d dBm SNR %.1f, %d bytes, checksum %s",
            mhz, sf, BW[bw > 6 ? 0 : bw], rssi, snr, len, crc > 0 ? "correct" : crc ? "wrong" : "absent");
    received++;
    if (sock < 0) return;
    if (crc == 1) { passed++; push(1700, json); }
    push(1702, json);
}

/* Level in dBm: the curve for FSK and the offset are from Semtech's library */
static int level(double v)
{
    return (int)(90.636423 + 0.420835 * v + 0.007129 * v * v - 0.000026 * v * v * v - 215.4 - 0.5);
}

static int waiting(void)
{
    int32_t hi = 0, lo = 0;
    lgw_reg_r(NB_BYTES, &hi); /* this one first */
    lgw_reg_r(NB_BYTES + 1, &lo);
    return hi << 8 | lo;
}

static int fetch(uint8_t *b, int max)
{
    /* Twice, as in Semtech's library: a single read can be wrong */
    int a = waiting(), c = waiting();
    if (c > a) a = c;
    if (a > max) a = max;
    if (a > 0 && lgw_mem_rb(0x4000, b, a, true)) { fprintf(stderr, "buffer not read\n"); return 0; }
    return a;
}

int main(int argc, char **argv)
{
    static uint8_t b[4096];
    out = fdopen(dup(1), "w");
    dup2(2, 1); /* the library prints to standard output */
    setvbuf(out, NULL, _IOLBF, 0);
    if (argc >= 3 && !open_server(argv[1], argv[2])) { fprintf(stderr, "bad EUI or address\n"); return 2; }
    if (lgw_connect(0, "/dev/spidev1.0")) { fprintf(stderr, "no concentrator\n"); return 1; }
    if (configure()) { fprintf(stderr, "FSK receiver not configured\n"); return 1; }
    for (int c = 0; c <= SERVICE; c++) fprintf(out, "%s%.1f", c ? " " : "LoRa receivers in kHz: ", khz(c));
    fprintf(out, "\n");
    bool always = argc == 4 && !strcmp(argv[3], "fanet-always");
    bool shared = always || (argc == 4 && !strcmp(argv[3], "fanet"));
    for (int i = 0; i < SHARED; i++) lgw_reg_r(SHARE[i].reg, &SHARE[i].normal);
    long last = ms();
    for (;;) {
        int found[3] = {0, 0, 0}, others = 0, broken = 0;
        paragliders = 0;
        for (unsigned p = 0; p < sizeof PLAN / sizeof *PLAN; p++) {
            share(shared && p >= 3 && (always || flying_hours()));
            listen_to(PLAN[p].hz, PLAN[p].kind);
            fetch(b, sizeof b); /* left over from the previous frequency */
            for (long t = ms(); ms() - t < DWELL_MS; usleep(20000)) {
                int n = fetch(b, sizeof b);
                for (int i = 0; i + HEAD + TAIL <= n;) {
                    int len = b[i + 2], total = HEAD + len + TAIL;
                    if (b[i] != 0xA5 || b[i + 1] != 0xC0) { i++; continue; }
                    if (i + total <= n) total += 2 * b[i + len + 21]; /* time stamps, if any */
                    if (i + total > n) { broken++; break; }
                    uint8_t sum = 0;
                    for (int j = 0; j < total - 1; j++) sum += b[i + j];
                    if (sum != b[i + total - 1]) { broken++; i++; continue; }
                    const uint8_t *pkt = b + i, *d = pkt + HEAD;
                    int modem = b[i + 5], dbm = level(b[i + len + 11]);
                    i += total;
                    if (modem != FSK_MODEM) { others++; lora(pkt); continue; }
                    if (len != LEN) { broken++; continue; }
                    int k = PLAN[p].kind;
                    found[k]++;
                    char x[2 * (6 + LEN) + 1];
                    for (int j = 0; j < 6; j++) sprintf(x + 2 * j, "%02X", KIND[k].tail[j]);
                    for (int j = 0; j < LEN; j++) sprintf(x + 12 + 2 * j, "%02X", d[j]);
                    say("PK %s %d %d %s", KIND[k].name, PLAN[p].hz / 1000, dbm, x);
                }
            }
        }
        say("alive: sync words FLARM %d, ADS-L %d, OGN %d; FANET %s %d, LoRa %d, broken %d",
                found[0], found[1], found[2], fanet ? "on" : "off", paragliders, others - paragliders, broken);
        if (sock >= 0 && ms() - last > 30000) { last = ms(); status(); }
    }
}
