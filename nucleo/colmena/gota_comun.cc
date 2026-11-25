# include "gota_comun.h"

# include "numero_hlsl.h"

namespace shd :: colmena {

namespace {

// Lo común : el cbuffer, los núcleos del SPH y recorrer los vecinos. La rejilla de
// vecinos es un hash : da la vuelta, así que el líquido puede ir a cualquier parte
// sin salirse de ella, y lo que coincida por la vuelta lo descarta la distancia

constexpr const char * comun_hlsl = R"(
cbuffer Gota {
  float4 paso;       // dt de cada subpaso (s), tiempo (s), 0, 0
  float4 inercia;    // lo que tira el arrastre del borde (x, y), apotema de las celdas ajenas, cuántas son
  float4 fuerzas;    // ancla, freno del ancla, vuelta de cada partícula a su sitio (cuerpo blando), su freno
  float4 superficie; // cohesión, viscosidad, velocidad máxima, 0
  float4 bordes;     // los de la vista: x0, y0, x1, y1
  float4 centro;     // el nodo en el mundo: x, y, radio que se ve; lo que tira la forma del líquido que sale
  float4 ajenas[32];     // las celdas de los otros racimos más cerca : x, y (radios), lados tapados (bits), 0
  float4 contactos[4];   // de dónde vienen (x, y), fuerza, 0
  float4 ritmo;          // subpasos de este fotograma, lo que duró (s), 0, 0
  float4 racimo;         // la forma : celdas, apotema de cada una (radios), su ρ² medio, 0; sin celdas, un círculo
  float4 celdas[32];     // los centros de sus celdas (radios), dos por elemento
  float4 hexagono;       // los hexágonos que se pintan : alto, ancho, radio de sus esquinas (radios), y lo que se deforman (0, sólidos)
  float4 color;          // el de sus hexágonos : rgba
};

static const float TAU = 6.2831853;
static const float PI = 3.1415927;
static const float H2 = H * H;
// las celdas del campo que toca una partícula : con menos, una sola ya pasa del contorno
// y se ve como un punto suelto
static const int ALCANCE = 4;
// la densidad de reposo : las partículas repartidas en el círculo de radio 1
static const float REPOSO = float(N) / PI;

float azar(uint x) {
  x ^= x >> 16; x *= 0x7feb352du; x ^= x >> 15; x *= 0x846ca68bu; x ^= x >> 16;
  return float(x >> 8) * (1.0 / 16777216.0);
}

// Poly6 y el gradiente de Spiky, en 2D
static const float POLY6 = 4.0 / (PI * H2 * H2 * H2 * H2);
static const float SPIKY = -30.0 / (PI * H2 * H2 * H);
float w_poly6(float r2) { float d = H2 - r2; return POLY6 * d * d * d; }
float2 g_spiky(float2 d, float r) { float k = H - r; return d / r * SPIKY * k * k; }

// Atrae a media distancia y repele un poco de cerca (Akinci) : como es más fuerte
// donde faltan vecinas, hace de tensión superficial
float cohesion_en(float r) {
  float q = r / H;
  float c = (1.0 - q) * (1.0 - q) * (1.0 - q) * q * q * q;
  return q > 0.5 ? c : 2.0 * c - 1.0 / 64.0;
}

// El calor al que tiende el líquido, en d del centro de masa : brazos fríos y calientes
// y más calor hacia el ojo. Es el del remolino de fluido que fue antes el vórtice, ya
// asentado, medido, no el de su arranque. Pasa de 1 a propósito : así el rojo del centro queda plano, y lo que se
// mezcla a su alrededor no lo apaga
float calor_remolino(float2 d, float tiempo) {
  float rho = length(d);
  float espiral = atan2(d.y, d.x) - 2.5 * log(1.0 / max(rho, 0.05)) - tiempo * 0.7;
  float brazo = 0.5 + 0.5 * cos(3.0 * espiral);
  float falta = saturate(1.0 - rho);
  return min(lerp(0.05, 0.8, brazo * brazo) + 1.65 * falta * falta, 1.3);
}

// La forma de la gota, negativa dentro : la de su racimo, la unión de sus celdas, hexágonos con
// la punta arriba pegados unos a otros; sin celdas, el círculo de radio 1 de nodos
float hexagono_punta(float2 p, float apotema) {
  const float3 k = float3(-0.866025404, 0.5, 0.577350269);
  p = abs(p.yx);
  p -= 2.0 * min(dot(k.xy, p), 0.0) * k.xy;
  p -= float2(clamp(p.x, -k.z * apotema, k.z * apotema), apotema);
  return length(p) * sign(p.y);
}
float forma_racimo(float2 x) {
  uint n = uint(racimo.x);
  if (n == 0u) return length(x) - 1.0;
  float d = 1e9;
  for (uint k = 0u; k < n; ++k) {
    float4 par = celdas[k >> 1];
    d = min(d, hexagono_punta(x - ((k & 1u) != 0u ? par.zw : par.xy), racimo.y));
  }
  return d;
}
// hacia dónde crece la forma en x : su gradiente, por diferencias
float2 hacia_fuera(float2 x) {
  const float e = 0.01;
  float2 g = float2(forma_racimo(x + float2(e, 0.0)) - forma_racimo(x - float2(e, 0.0)), forma_racimo(x + float2(0.0, e)) - forma_racimo(x - float2(0.0, e)));
  float l = length(g);
  return l > 1e-6 ? g / l : float2(0.0, 0.0);
}

// Los otros racimos, con su forma de verdad : sus celdas cercanas, hexágonos pegados con la punta
// arriba. Cada lado mira hacia una vecina, de 60 en 60 grados; los tapados, los que tocan otra
// celda ajena, no son salida
static const float2 LADOS[6] = {
  float2(1.0, 0.0), float2(0.5, 0.866025404), float2(-0.5, 0.866025404),
  float2(-1.0, 0.0), float2(-0.5, -0.866025404), float2(0.5, -0.866025404)
};
bool en_ajena(float2 x) {
  for (uint i = 0u; i < uint(inercia.w); ++i) {
    float2 u = x - ajenas[i].xy;
    float lejos = 0.0;
    [unroll] for (uint k = 0u; k < 6u; ++k) lejos = max(lejos, dot(u, LADOS[k]));
    if (lejos < inercia.z) return true;
  }
  return false;
}

// Lo que se mete en una celda ajena sale por el lado libre que la deja más cerca de `casa`, su sitio
// en su racimo : en un roce, la cara por la que entró; y si un salto la deja hundida (un racimo que
// salta de encaje en encaje), vuelve a su cuerpo y no se rompe. Salir por el lado más cercano, sin más, la sacaba a veces al otro lado de la celda, lejos de su racimo, y
// su hexágono se estiraba por encima del otro. Por un lado tapado saldría dentro de la celda de al
// lado. Dos vueltas : salir cerca de una esquina puede dejarla en la vecina, y la segunda la saca
float2 chocar(float2 x, float2 casa) {
  for (uint vuelta = 0u; vuelta < 2u; ++vuelta) {
    x = clamp(x, bordes.xy, bordes.zw);
    for (uint i = 0u; i < uint(inercia.w); ++i) {
      float2 u = x - ajenas[i].xy;
      uint tapados = uint(ajenas[i].z);
      bool dentro = true;
      float mejor = 1e9;
      float2 sale = x;
      [unroll] for (uint k = 0u; k < 6u; ++k) {
        float h = inercia.z - dot(u, LADOS[k]);
        dentro = dentro && h > 0.0;
        float2 p = x + LADOS[k] * h;
        float2 e = p - casa;
        if (((tapados >> k) & 1u) == 0u && dot(e, e) < mejor) { mejor = dot(e, e); sale = p; }
      }
      if (dentro) x = sale;
    }
  }
  return x;
}

// lo más pequeño que se dibuja suelto
static const float GRUMO = 5.0;      // celdas del campo

// Las vecinas de PUNTO : `m`, su puesto en el orden por celdas (lista[m] es su número)
#define VECINOS(PUNTO, CUERPO) { \
  int2 c0 = int2(floor((PUNTO) / H)); \
  for (int cy = -1; cy <= 1; ++cy) { for (int cx = -1; cx <= 1; ++cx) { \
    uint c = uint(((c0.y + cy) & (LADO - 1)) * LADO + ((c0.x + cx) & (LADO - 1))); \
    uint fin_c = inicio[c] + cuentas[c]; \
    for (uint m = inicio[c]; m < fin_c; ++m) { CUERPO } \
  } } \
}
)" ;

// La rejilla de M × M que cubre la vista de la gota : la de lo cerca (CercaGota) y la de los
// trozos sueltos. En nodos era también la del fluido de los canales (Navier-Stokes), que aquí
// no está

constexpr const char * canal_hlsl = R"(
static const float CELDA_C = 2.0 * VISTA / float(M);   // radios
float2 centro_celda(int2 c) { return (float2(c) + 0.5) * CELDA_C - VISTA; }
// el índice, siempre dentro de la rejilla : en HLSL «a && b» evalúa las dos partes, y leer
// fuera de la memoria con una celda del borde dejaba la GPU sin pintar
int ic(int2 c) { int2 q = clamp(c, 0, int(M) - 1); return q.y * int(M) + q.x; }
bool dentro_c(int2 c) { return all(c >= 0) && all(c < int(M)); }
// lo que deja una partícula llena, como en el pintado
float lleno_campo() {
  float celdas = float(G) / (2.0 * VISTA);
  return float(N) / PI / (celdas * celdas) * PI * float(ALCANCE * ALCANCE) / 3.0 * 256.0;
}
)" ;

}  // namespace

std :: string hlsl_gota(const DescGota & desc) {

	return "#define N " + std :: to_string(desc.particulas) + "u\n#define LADO " + std :: to_string(desc.lado_vecinos) + "\n#define G " + std :: to_string(desc.lado_campo) + "u\n#define H " + numero_hlsl(desc.alcance) + "\n#define VISTA " + numero_hlsl(desc.vista) + "\n#define M " + std :: to_string(lado_canal) + "u\n" + comun_hlsl + canal_hlsl ;

}

}  // namespace shd :: colmena
