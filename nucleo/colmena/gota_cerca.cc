# include "gota_cerca.h"

# include "bloque_hlsl.h"

# include "gota_comun.h"

# include "pipeline_comun.h"

# include <vector>

using namespace Diligent ;

namespace shd :: colmena {

namespace {

// Iteraciones por fotograma de lo cerca (8 celdas), y cuántas hace cada lanzamiento de bloque.
// Lanzamientos pares : el resultado queda en el [0] de la pareja, que es el que se lee

constexpr Uint32 pasadas_cerca = 8 , iter_cerca = 4 ;

static_assert(pasadas_cerca % iter_cerca == 0 && (pasadas_cerca / iter_cerca) % 2 == 0) ;

// la rejilla entera : su diagonal en celdas, redondeada a un número par de lanzamientos

constexpr Uint32 pasadas_rejilla = (lado_canal * 3 / 2 / (iter_cerca * 2) + 1) * iter_cerca * 2 ;

static_assert((pasadas_rejilla / iter_cerca) % 2 == 0 && pasadas_rejilla >= lado_canal * 1414 / 1000) ;

// el lado del bloque, en celdas : un grupo de lado × lado hilos

constexpr Uint32 lado_bloque = 32 ;

static_assert(lado_canal % lado_bloque == 0) ;

// Qué celdas son de la gota (2) y cuáles no (0) : donde la gota cubre más de la mitad, y no es
// pared ni nodo. En nodos la máscara marcaba también los canales (1), para el fluido; aquí no hay
// fluido, y lo cerca solo necesita la gota

constexpr const char * cerca_mascara_hlsl = R"(
StructuredBuffer<uint> campo;
RWStructuredBuffer<uint> masc;
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  int2 c = int2(id.xy);
  if (!dentro_c(c)) return;
  float2 x = centro_celda(c);
  int2 q = clamp(int2(floor((x + VISTA) / (2.0 * VISTA) * float(G))), 0, int(G) - 1);
  uint k = (uint(q.y) * G + uint(q.x)) * 2u;
  float cubre = float(campo[k]) / lleno_campo();
  bool solido = any(x < bordes.xy) || any(x > bordes.zw);
  solido = solido || en_ajena(x);
  masc[ic(c)] = !solido && cubre > 0.5 ? 2u : 0u;
}
)" ;

// Lo lejos que queda cada celda de la gota, en línea recta, sin paredes : el anillo que le pinta
// el líquido de los enlaces sigue así su forma. Cada celda toma la menor de sus vecinas más el
// paso. Va en bloques (bloque_hlsl.h) : el resultado es el mismo bit a bit, con 2 lanzamientos
// en vez de 8. En nodos se quedaba en 1 radio : al canal le bastaba, y el cuello del líquido se
// funde con la gota más cerca de lo que mide su radio, 60. En la colmena las gotas miden de 12 a
// 38 y el cuello se funde hasta a 2 radios : con el tope, la distancia dejaba de crecer y el cuello
// engordaba, y se cortaba en recto en el borde de la rejilla. Aquí llega a toda la rejilla

constexpr const char * cerca_hlsl = R"(
static const float LEJOS = 1e3;   // radios : aún sin saber, o donde la gota no llega
StructuredBuffer<uint> masc;
StructuredBuffer<float> cer_ent;
RWStructuredBuffer<float> cer_sal;
groupshared uint b_masc[CELDAS_B];
groupshared float b_cer[CELDAS_B];
[numthreads(T_B, T_B, 1)]
void main(uint3 g : SV_GroupID, uint3 t : SV_GroupThreadID) {
  int2 origen = int2(g.xy) * T - K;
  uint hilo = t.y * uint(T_B) + t.x;
  for (uint s = hilo; s < CELDAS_B; s += HILOS_B) {
    int2 c = celda_b(origen, s);
    b_masc[s] = dentro_c(c) ? masc[ic(c)] : FUERA;
    b_cer[s] = cer_ent[ic(c)];
  }
  GroupMemoryBarrierWithGroupSync();
  for (int it = 0; it < K; ++it) {
    float nuevo[POR_HILO];
    for (uint q = 0u; q < POR_HILO; ++q) {
      uint s = min(hilo + q * HILOS_B, CELDAS_B - 1u);
      nuevo[q] = b_cer[s];
      if (!interior_b(s) || b_masc[s] == FUERA) continue;
      if (b_masc[s] == 2u) { nuevo[q] = 0.0; continue; }
      float d = LEJOS;
      for (int y = -1; y <= 1; ++y) {
        for (int x = -1; x <= 1; ++x) {
          uint e = puesto_b(s, x, y);
          if (x == 0 && y == 0) continue;
          if (b_masc[e] == FUERA) continue;
          d = min(d, b_cer[e] + CELDA_C * ((x != 0 && y != 0) ? 1.41421 : 1.0));
        }
      }
      nuevo[q] = d;
    }
    GroupMemoryBarrierWithGroupSync();
    for (uint q = 0u; q < POR_HILO; ++q) { uint s = hilo + q * HILOS_B; if (s < CELDAS_B) b_cer[s] = nuevo[q]; }
    GroupMemoryBarrierWithGroupSync();
  }
  int2 l = int2(t.xy) + K;
  int2 c = origen + l;
  if (dentro_c(c)) cer_sal[ic(c)] = b_cer[uint(l.y * R + l.x)];
}
)" ;

// Lo cerca, de `n` celdas, empezando lejos (LEJOS) : a ceros, la gota recién creada estaba en
// toda la rejilla, y el anillo la llenaba hasta que la distancia crecía

RefCntAutoPtr<IBuffer> lejana(const Gpu & gpu , Uint64 n) {

	BufferDesc desc ;

	desc.Name = "Colmena gota cerca" ;

	desc.Usage = USAGE_DEFAULT ;

	desc.BindFlags = BIND_SHADER_RESOURCE | BIND_UNORDERED_ACCESS ;

	desc.Mode = BUFFER_MODE_STRUCTURED ;

	desc.ElementByteStride = sizeof(float) ;

	desc.Size = n * sizeof(float) ;

	desc.ImmediateContextMask = gpu.mascara ;

	const std :: vector<float> lejos(static_cast<std :: size_t>(n) , 1e3f) ;

	BufferData datos(lejos.data() , desc.Size) ;

	RefCntAutoPtr<IBuffer> b ;

	gpu.device->CreateBuffer(desc , &datos , &b) ;

	return b ;

}

}  // namespace

bool CercaGota :: crear(const Gpu & gpu , IBuffer * uniforme , const std :: string & hlsl , IBuffer * campo , std :: string & error) {

	gpu_ = gpu ;

	const Uint64 cc = static_cast<Uint64>(lado_canal) * lado_canal ;

	masc_ = gpu_campo(gpu_ , { cc , 4 , "Colmena gota mascara" }) ;

	for (int k = 0 ; k < 2 ; k++) { cer_[k] = lejana(gpu_ , cc) ; }

	if (!masc_ || !cer_[0] || !cer_[1]) { return gpu_fallo(error , "No se pudieron crear los campos de lo cerca de la gota") ; }

	const std :: vector<Recurso> fijos{ { "Gota" , uniforme } } ;

	mascara_k_ = gpu_kernel(gpu_ , { "Colmena gota mascara" , hlsl + cerca_mascara_hlsl , fijos , lado_canal / 8 , lado_canal / 8 } , error) ;

	const std :: string con_k = "#define K " + std :: to_string(iter_cerca) + "\n#define T_B " + std :: to_string(lado_bloque) + "\n" + bloque_hlsl + cerca_hlsl ;

	cerca_k_ = gpu_kernel(gpu_ , { "Colmena gota cerca" , hlsl + con_k , fijos , lado_canal / lado_bloque , lado_canal / lado_bloque } , error) ;

	if (!mascara_k_.pipeline || !cerca_k_.pipeline) { return false ; }

	mascara_b_ = gpu_atar(mascara_k_ , { { "campo" , gpu_lectura(campo) } , { "masc" , gpu_escritura(masc_) } }) ;

	for (int k = 0 ; k < 2 ; k++) {

		cerca_b_[k] = gpu_atar(cerca_k_ , { { "masc" , gpu_lectura(masc_) } , { "cer_ent" , gpu_lectura(cer_[k]) } , { "cer_sal" , gpu_escritura(cer_[1 - k]) } }) ;

	}

	return true ;

}

std :: vector<std :: string> CercaGota :: tramos() { return { "gota mascara" , "gota cerca" } ; }

void CercaGota :: avanzar(IDeviceContext * ctx , Medidor * banco , std :: size_t primera) {

	{

		Tramo t(banco , primera , Etapa :: subir , gpu_.device , ctx) ;

		gpu_lanzar(ctx , mascara_k_ , mascara_b_ , { masc_ }) ;

	}

	// 8 celdas por fotograma, y queda en [0]. El primero, la rejilla entera, de lado a lado en
	// diagonal : la distancia nace lejos, y sin esto el cuello tardaba unos fotogramas en fundirse
	// con la gota

	Tramo t(banco , primera + 1 , Etapa :: subir , gpu_.device , ctx) ;

	const Uint32 pasadas = calculada_ ? pasadas_cerca : pasadas_rejilla ;

	for (Uint32 k = 0 ; k < pasadas / iter_cerca ; k++) { gpu_lanzar(ctx , cerca_k_ , cerca_b_[k % 2] , { cer_[1 - k % 2] }) ; }

	calculada_ = true ;

}

}  // namespace shd :: colmena
