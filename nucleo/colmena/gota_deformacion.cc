# include "gota_deformacion.h"

# include "gota_comun.h"

# include "pipeline_comun.h"

using namespace Diligent ;

namespace shd :: colmena {

namespace {

// En coma fija : el desplazamiento por su peso, y el peso, por ESCALA_D. ALCANCE_D, las celdas a cada
// lado que toca una partícula : con una sola (bilineal), cada celda promediaba cinco partículas, el
// campo salía ruidoso y, donde variaba más deprisa que los vértices, los triángulos de un hexágono se
// plegaban y se veía rasgado

constexpr const char * comun_deformacion_hlsl = R"(
static const float ESCALA_D = 65536.0;
static const int ALCANCE_D = 3;
float2 celda_deformacion(float2 r) { return (r + VISTA) / (2.0 * VISTA) * float(LD) - 0.5; }
)" ;

constexpr const char * limpiar_deformacion_hlsl = R"(
RWStructuredBuffer<int> desp;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) { if (id.x < LD * LD * 3u) desp[id.x] = 0; }
)" ;

// Cada partícula, en las celdas a menos de ALCANCE_D de su sitio de reposo, con un peso que baja suave
// hasta cero en el borde : el campo es continuo

constexpr const char * salpicar_deformacion_hlsl = R"(
StructuredBuffer<float4> estado;
StructuredBuffer<float2> hogar;
RWStructuredBuffer<int> desp;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  uint i = id.x;
  if (i >= N) return;
  float2 h = hogar[i];
  float2 d = estado[i].xy - h;
  float2 g = celda_deformacion(h);
  int2 a = int2(round(g));
  for (int y = -ALCANCE_D; y <= ALCANCE_D; ++y) {
    for (int x = -ALCANCE_D; x <= ALCANCE_D; ++x) {
      int2 c = a + int2(x, y);
      if (any(c < 0) || any(c >= int(LD))) continue;
      float2 u = g - float2(c);
      float q = saturate(1.0 - dot(u, u) / float(ALCANCE_D * ALCANCE_D));
      float w = q * q;
      if (w <= 0.0) continue;
      uint e = (uint(c.y) * LD + uint(c.x)) * 3u;
      InterlockedAdd(desp[e], int(round(d.x * w * ESCALA_D)));
      InterlockedAdd(desp[e + 1u], int(round(d.y * w * ESCALA_D)));
      InterlockedAdd(desp[e + 2u], int(round(w * ESCALA_D)));
    }
  }
}
)" ;

// Lo que lee quien dibuja : el desplazamiento y el peso, cada uno interpolado entre las cuatro celdas
// de alrededor, y luego divididos. Así es continuo también donde acaban las partículas : leer el
// cociente de cada celda y saltarse las vacías daba saltos

constexpr const char * leer_deformacion_hlsl = R"(
StructuredBuffer<int> desp;
float2 desplazamiento_en(float2 r) {
  float2 g = clamp(celda_deformacion(r), 0.0, float(LD) - 1.001);
  int2 a = int2(floor(g));
  float2 f = g - float2(a);
  float3 suma = float3(0.0, 0.0, 0.0);
  [unroll] for (uint k = 0u; k < 4u; ++k) {
    int2 o = int2(k & 1u, k >> 1);
    uint e = (uint(a.y + o.y) * LD + uint(a.x + o.x)) * 3u;
    float w = (o.x != 0 ? f.x : 1.0 - f.x) * (o.y != 0 ? f.y : 1.0 - f.y);
    suma += w * float3(desp[e], desp[e + 1u], desp[e + 2u]);
  }
  return suma.z > 0.5 ? suma.xy / suma.z : float2(0.0, 0.0);
}
)" ;

std :: string definiciones() { return "#define LD " + std :: to_string(lado_deformacion) + "u\n" + comun_deformacion_hlsl ; }

}  // namespace

std :: string hlsl_deformacion() { return definiciones() + leer_deformacion_hlsl ; }

bool DeformacionGota :: crear(const Gpu & gpu , IBuffer * uniforme , const std :: string & hlsl , const ParticulasGota :: Lecturas & particulas , std :: string & error) {

	gpu_ = gpu ;

	desp_ = gpu_campo(gpu_ , { static_cast<Uint64>(lado_deformacion) * lado_deformacion * 3 , 4 , "Colmena gota deformacion" }) ;

	if (!desp_) { return gpu_fallo(error , "No se pudo crear el campo de la deformación de la gota") ; }

	const std :: vector<Recurso> fijos{ { "Gota" , uniforme } } ;

	limpiar_ = gpu_kernel(gpu_ , { "Colmena gota limpiar deformacion" , hlsl + definiciones() + limpiar_deformacion_hlsl , fijos , grupos_gota(lado_deformacion * lado_deformacion * 3) , 1 } , error) ;

	salpicar_ = gpu_kernel(gpu_ , { "Colmena gota salpicar deformacion" , hlsl + definiciones() + salpicar_deformacion_hlsl , fijos , grupos_gota(desc_gota().particulas) , 1 } , error) ;

	if (!limpiar_.pipeline || !salpicar_.pipeline) { return false ; }

	limpiar_b_ = gpu_atar(limpiar_ , { { "desp" , gpu_escritura(desp_) } }) ;

	for (int k = 0 ; k < 2 ; k++) {

		salpicar_b_[k] = gpu_atar(salpicar_ , { { "estado" , gpu_lectura(particulas.estado[k]) } , { "hogar" , gpu_lectura(particulas.hogar) } , { "desp" , gpu_escritura(desp_) } }) ;

	}

	return true ;

}

void DeformacionGota :: avanzar(IDeviceContext * ctx , int actual , Medidor * banco , std :: size_t primera) {

	Tramo t(banco , primera , Etapa :: subir , gpu_.device , ctx) ;

	gpu_lanzar(ctx , limpiar_ , limpiar_b_ , { desp_ }) ;

	gpu_lanzar(ctx , salpicar_ , salpicar_b_[actual] , { desp_ }) ;

}

}  // namespace shd :: colmena
