# include "gota_particulas.h"

# include "gota_comun.h"

# include "pipeline_comun.h"

using namespace Diligent ;

namespace shd :: colmena {

namespace {

// Las vecinas, ordenadas por celda (contar, sumar los prefijos, repartir y ordenar
// dentro de cada celda por su número) : las de una celda quedan seguidas en memoria,
// y la presión y la velocidad se calculan en ese orden, con sus posiciones ya
// ordenadas. Antes cada celda tenía sitio para 24 y leer la posición de cada vecina
// era un salto por la memoria; además, el orden de llegada de los atómicos cambiaba
// las sumas en cada ejecución. Ahora la gota se repite igual, y en un choque no se
// pierde ninguna vecina

// Al arrancar, ya con la forma del racimo : las partículas, repartidas entre sus celdas, y en cada
// una un girasol estirado hasta el borde del hexágono (con la punta arriba : sus lados, a la
// apotema, de 60 en 60 grados desde la horizontal). En nodos, un disco : aquí la gota tardaba una
// décima de segundo en tomar su forma, y se veía. Sin celdas, el disco. Ya con su calor

constexpr const char * sembrar_hlsl = R"(
RWStructuredBuffer<float4> estado;
RWStructuredBuffer<float> calor;
RWStructuredBuffer<float2> empuje;
RWStructuredBuffer<float2> hogar;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  uint i = id.x;
  if (i >= N) return;
  uint n = uint(racimo.x);
  float2 x;
  if (n == 0u) {
    float r = sqrt((float(i) + 0.5) / float(N));
    float a = float(i) * 2.3999632;
    x = r * float2(cos(a), sin(a));
  } else {
    // la celda k tiene las partículas de la primera de k a la primera de k + 1
    uint k = i * n / N;
    uint primera = (k * N + n - 1u) / n;
    uint cuantas = ((k + 1u) * N + n - 1u) / n - primera;
    float j = float(i - primera);
    float r = sqrt((j + 0.5) / float(cuantas));
    float a = j * 2.3999632;
    float lado = fmod(a + PI / 6.0, PI / 3.0) - PI / 6.0;
    float4 par = celdas[k >> 1];
    float2 centro_celda = (k & 1u) != 0u ? par.zw : par.xy;
    x = centro_celda + r * racimo.y / cos(lado) * float2(cos(a), sin(a));
  }
  estado[i] = float4(x, 0.0, 0.0);
  hogar[i] = x;
  calor[i] = calor_remolino(x, 0.0);
  empuje[i] = float2(0.0, 0.0);
}
)" ;

// El centro de masa y su velocidad, con una muestra : en un hilo de GPU, leerlas todas
// es caro, y están repartidas sin orden

constexpr const char * medir_hlsl = R"(
StructuredBuffer<float4> estado;
RWStructuredBuffer<float4> medida;
[numthreads(1, 1, 1)]
void main() {
  float4 s = float4(0.0, 0.0, 0.0, 0.0);
  for (uint i = 0u; i < N; i += 16u) s += estado[i];
  medida[0] = s / float(N / 16u);
}
)" ;

// Las fuerzas y la posición prevista

constexpr const char * predecir_hlsl = R"(
RWStructuredBuffer<float4> estado;
StructuredBuffer<float2> empuje;
StructuredBuffer<float4> medida;
RWStructuredBuffer<float2> prevista;
StructuredBuffer<float2> hogar;

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  uint i = id.x;
  if (i >= N) return;
  float dt = paso.x;
  float2 x = estado[i].xy;
  float2 v = estado[i].zw;
  float2 c = medida[0].xy;
  float2 vc = medida[0].zw;
  float2 a = empuje[i];
  // el ancla devuelve el líquido a su nodo tras un choque : no cambia su forma
  a += -fuerzas.x * c - fuerzas.y * vc;
  // el arrastre : el líquido va en el marco del nodo, así que arrastrarlo no lo separa
  // de su enlace, y lo que se queda atrás es el borde. El núcleo tira al otro lado, lo
  // justo para que el centro de masa no se mueva : con el ρ² medio de la forma del racimo (en nodos,
  // el del disco, 0,5 : con él, en un racimo el tirón no sumaba cero y corría la gota)
  float2 d = x - c;
  a += inercia.xy * (min(dot(d, d), 1.0) - racimo.z);
  // la forma del racimo : lo que se sale de ella vuelve, y a partir de 0,05 fuera, más fuerte y
  // frenado, como en nodos volvía al disco : lo que salpica vuelve enseguida y se funde. En nodos,
  // además, cada partícula caía hacia el centro de masa, y eso la hacía redonda; y estaba el flujo
  // (el remolino, los chorros y la pulsación), que aquí no está
  float f = forma_racimo(x);
  if (f > 0.0) {
    float fuera = max(f - 0.05, 0.0);
    a -= hacia_fuera(x) * (centro.w * f + fuera * 200.0);
    v *= exp(-dt * min(fuera * 60.0, 20.0));
  }
  // el cuerpo blando : cada partícula vuelve a su sitio en el racimo, donde se sembró, con un
  // muelle amortiguado. Se deforma al chocar o al arrastrarla, pero no se rompe, y en reposo vuelve
  // exacta a su forma (Katana, 2026-11-24 : «un fluido que se deforma cuando choca, que no se rompe y
  // que en reposo se solidifica»)
  a -= fuerzas.z * (x - hogar[i]) + fuerzas.w * v;
  // lo que choca empuja al líquido desde su lado
  for (uint m = 0u; m < 4u; ++m) {
    if (contactos[m].z <= 0.0) continue;
    float2 e = x - (c + contactos[m].xy * 0.8);
    a -= contactos[m].xy * contactos[m].z * exp(-dot(e, e) / 0.25);
  }
  // En nodos, aquí el líquido envolvía los nodos que entraban en la gota. En la colmena lo que
  // choca son otras gotas, y una gota no envuelve a otra : solo choca con ella (chocar)
  v += a * dt;
  float rapidez = length(v);
  if (rapidez > superficie.z) v *= superficie.z / rapidez;
  estado[i] = float4(x, v);
  prevista[i] = chocar(x + v * dt, hogar[i]);
}
)" ;

// La rejilla de vecinos : limpiar, contar, sumar los prefijos, repartir, ordenar cada celda
// y reunir las posiciones en ese orden

constexpr const char * limpiar_hlsl = R"(
RWStructuredBuffer<uint> cuentas;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) { cuentas[id.x] = 0u; }
)" ;

constexpr const char * celda_hlsl = R"(
uint celda(float2 x) {
  int2 c = int2(floor(x / H));
  return uint((c.y & (LADO - 1)) * LADO + (c.x & (LADO - 1)));
}
)" ;

// cuántas caen en cada celda, y el puesto en que llegó cada una a la suya
constexpr const char * contar_hlsl = R"(
StructuredBuffer<float2> prevista;
RWStructuredBuffer<uint> cuentas;
RWStructuredBuffer<uint> llegada;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  if (id.x >= N) return;
  uint p;
  InterlockedAdd(cuentas[celda(prevista[id.x])], 1u, p);
  llegada[id.x] = p;
}
)" ;

// dónde empieza cada celda : la suma de las anteriores, en un solo grupo (enteros : sale
// siempre igual)
constexpr const char * prefijo_hlsl = R"(
StructuredBuffer<uint> cuentas;
RWStructuredBuffer<uint> inicio;
static const uint CELDAS = uint(LADO * LADO);
static const uint TROZO = (CELDAS + 1023u) / 1024u;
groupshared uint parcial[1024];
[numthreads(1024, 1, 1)]
void main(uint3 id : SV_GroupThreadID) {
  uint t = id.x;
  uint s = 0u;
  for (uint k = 0u; k < TROZO; ++k) { uint c = t * TROZO + k; if (c < CELDAS) s += cuentas[c]; }
  parcial[t] = s;
  GroupMemoryBarrierWithGroupSync();
  for (uint d = 1u; d < 1024u; d <<= 1u) {
    // el índice, siempre dentro : en HLSL las dos ramas de «?:» se evalúan
    uint v = parcial[t >= d ? t - d : 0u];
    GroupMemoryBarrierWithGroupSync();
    if (t >= d) parcial[t] += v;
    GroupMemoryBarrierWithGroupSync();
  }
  uint antes = parcial[t] - s;
  for (uint k = 0u; k < TROZO; ++k) {
    uint c = t * TROZO + k;
    if (c < CELDAS) { inicio[c] = antes; antes += cuentas[c]; }
  }
}
)" ;

constexpr const char * repartir_hlsl = R"(
StructuredBuffer<float2> prevista;
StructuredBuffer<uint> inicio;
StructuredBuffer<uint> llegada;
RWStructuredBuffer<uint> lista;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  if (id.x >= N) return;
  lista[inicio[celda(prevista[id.x])] + llegada[id.x]] = id.x;
}
)" ;

// las de cada celda, por su número : el orden de llegada cambia en cada ejecución
constexpr const char * ordenar_hlsl = R"(
StructuredBuffer<uint> inicio;
StructuredBuffer<uint> cuentas;
RWStructuredBuffer<uint> lista;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  if (id.x >= uint(LADO * LADO)) return;
  uint a = inicio[id.x];
  uint n = cuentas[id.x];
  for (uint s = 1u; s < n; ++s) {
    uint v = lista[a + s];
    uint t = s;
    // en HLSL «&&» evalúa las dos partes : con t = 0, el índice no puede salirse por debajo
    while (t > 0u && lista[a + max(t, 1u) - 1u] > v) { lista[a + t] = lista[a + t - 1u]; --t; }
    lista[a + t] = v;
  }
}
)" ;

// las posiciones previstas y las de partida, en el orden de la lista
constexpr const char * reunir_hlsl = R"(
StructuredBuffer<uint> lista;
StructuredBuffer<float2> prevista;
StructuredBuffer<float4> estado;
RWStructuredBuffer<float2> pos;
RWStructuredBuffer<float2> partida;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  if (id.x >= N) return;
  uint i = lista[id.x];
  pos[id.x] = prevista[i];
  partida[id.x] = estado[i].xy;
}
)" ;

// La presión (Position Based Fluids) : la densidad de cada partícula, y lo que hay
// que moverla para que no pase de la de reposo. Solo empuja, nunca tira : tirar lo
// hace la cohesión, y así no se apelotona en la superficie. Cada hilo, un puesto de la
// lista : las de un grupo están juntas, y leen casi las mismas vecinas

constexpr const char * lambda_hlsl = R"(
StructuredBuffer<float2> pos;
StructuredBuffer<uint> inicio;
StructuredBuffer<uint> cuentas;
RWStructuredBuffer<float> lambda;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  uint k = id.x;
  if (k >= N) return;
  float2 xi = pos[k];
  float densidad = 0.0, suma = 0.0;
  float2 gi = float2(0.0, 0.0);
  VECINOS(xi, {
    float2 d = xi - pos[m];
    float r2 = dot(d, d);
    if (r2 < H2) {
      densidad += w_poly6(r2);
      if (r2 > 1e-10 && m != k) {
        float2 g = g_spiky(d, sqrt(r2)) / REPOSO;
        gi += g;
        suma += dot(g, g);
      }
    }
  })
  float c = max(densidad / REPOSO - 1.0, 0.0);
  lambda[k] = -c / (suma + dot(gi, gi) + 100.0);
}
)" ;

constexpr const char * desplazar_hlsl = R"(
StructuredBuffer<float2> pos;
StructuredBuffer<float> lambda;
StructuredBuffer<uint> inicio;
StructuredBuffer<uint> cuentas;
RWStructuredBuffer<float2> corregida;
StructuredBuffer<uint> lista;
StructuredBuffer<float2> hogar;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  uint k = id.x;
  if (k >= N) return;
  float2 xi = pos[k];
  float li = lambda[k];
  float2 mueve = float2(0.0, 0.0);
  VECINOS(xi, {
    float2 d = xi - pos[m];
    float r2 = dot(d, d);
    if (r2 < H2 && r2 > 1e-10 && m != k) mueve += (li + lambda[m]) * g_spiky(d, sqrt(r2));
  })
  mueve /= REPOSO;
  float largo = length(mueve);
  if (largo > 0.3 * H) mueve *= 0.3 * H / largo;
  corregida[k] = chocar(xi + mueve, hogar[lista[k]]);
}
)" ;

// La velocidad que ha salido, la viscosidad y la cohesión del paso siguiente : de vuelta a
// cada partícula por su número

constexpr const char * velocidad_hlsl = R"(
StructuredBuffer<uint> lista;
StructuredBuffer<float2> partida;
StructuredBuffer<float2> acabada;
StructuredBuffer<uint> inicio;
StructuredBuffer<uint> cuentas;
RWStructuredBuffer<float4> ahora;
RWStructuredBuffer<float2> empuje;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
  uint k = id.x;
  if (k >= N) return;
  float dt = max(paso.x, 1e-5);
  float2 xi = acabada[k];
  float2 vi = (xi - partida[k]) / dt;
  float2 suave = float2(0.0, 0.0);
  float2 tira = float2(0.0, 0.0);
  VECINOS(xi, {
    float2 d = xi - acabada[m];
    float r2 = dot(d, d);
    if (r2 < H2 && r2 > 1e-10 && m != k) {
      float r = sqrt(r2);
      float2 vj = (acabada[m] - partida[m]) / dt;
      suave += (vj - vi) * w_poly6(r2);
      tira -= d / r * cohesion_en(r);
    }
  })
  vi += suave * superficie.y / REPOSO;
  uint i = lista[k];
  ahora[i] = float4(xi, vi);
  empuje[i] = tira * superficie.x;
}
)" ;

}  // namespace

bool ParticulasGota :: crear(const Gpu & gpu , const DescGota & desc , IBuffer * uniforme , const std :: string & hlsl , std :: string & error) {

	gpu_ = gpu ;

	desc_ = desc ;

	if (!crear_campos(error) || !crear_kernels(uniforme , hlsl , error)) { return false ; }

	atar() ;

	return true ;

}

bool ParticulasGota :: crear_campos(std :: string & error) {

	const Uint64 n = desc_.particulas , celdas = static_cast<Uint64>(desc_.lado_vecinos) * desc_.lado_vecinos ;

	for (int k = 0 ; k < 2 ; k++) {

		estado_[k] = gpu_campo(gpu_ , { n , 16 , "Colmena gota estado" }) ;

		calor_[k] = gpu_campo(gpu_ , { n , 4 , "Colmena gota calor" }) ;

		pos_[k] = gpu_campo(gpu_ , { n , 8 , "Colmena gota posiciones ordenadas" }) ;

		if (!estado_[k] || !calor_[k] || !pos_[k]) { return gpu_fallo(error , "No se pudieron crear los campos de la gota") ; }

	}

	prevista_ = gpu_campo(gpu_ , { n , 8 , "Colmena gota prevista" }) ;

	partida_ = gpu_campo(gpu_ , { n , 8 , "Colmena gota partida" }) ;

	empuje_ = gpu_campo(gpu_ , { n , 8 , "Colmena gota empuje" }) ;

	hogar_ = gpu_campo(gpu_ , { n , 8 , "Colmena gota hogar" }) ;

	medida_ = gpu_campo(gpu_ , { 1 , 16 , "Colmena gota medida" }) ;

	lambda_ = gpu_campo(gpu_ , { n , 4 , "Colmena gota lambda" }) ;

	cuentas_ = gpu_campo(gpu_ , { celdas , 4 , "Colmena gota cuentas" }) ;

	inicio_ = gpu_campo(gpu_ , { celdas , 4 , "Colmena gota inicio" }) ;

	llegada_ = gpu_campo(gpu_ , { n , 4 , "Colmena gota llegada" }) ;

	lista_ = gpu_campo(gpu_ , { n , 4 , "Colmena gota lista" }) ;

	const bool bien = prevista_ && partida_ && empuje_ && medida_ && lambda_ && cuentas_ && inicio_ && llegada_ && lista_ && hogar_ ;

	return bien || gpu_fallo(error , "No se pudieron crear los campos de la gota") ;

}

bool ParticulasGota :: crear_kernels(IBuffer * uniforme , const std :: string & hlsl , std :: string & error) {

	const std :: vector<Recurso> fijos{ { "Gota" , uniforme } } ;

	const Uint32 todas = grupos_gota(desc_.particulas) ;

	const Uint32 celdas = grupos_gota(desc_.lado_vecinos * desc_.lado_vecinos) ;

	const auto kernel = [&](const char * nombre , const std :: string & codigo , Uint32 cuantos , Kernel & k) {

		k = gpu_kernel(gpu_ , { nombre , hlsl + codigo , fijos , cuantos , 1 } , error) ;

		return k.pipeline.RawPtr() != nullptr ;

	} ;

	return kernel("Colmena gota sembrar" , sembrar_hlsl , todas , sembrar_)

		&& kernel("Colmena gota medir" , medir_hlsl , 1 , medir_)

		&& kernel("Colmena gota predecir" , predecir_hlsl , todas , predecir_)

		&& kernel("Colmena gota limpiar" , limpiar_hlsl , celdas , limpiar_)

		&& kernel("Colmena gota contar" , std :: string(celda_hlsl) + contar_hlsl , todas , contar_)

		&& kernel("Colmena gota prefijo" , prefijo_hlsl , 1 , prefijo_)

		&& kernel("Colmena gota repartir" , std :: string(celda_hlsl) + repartir_hlsl , todas , repartir_)

		&& kernel("Colmena gota ordenar" , ordenar_hlsl , celdas , ordenar_)

		&& kernel("Colmena gota reunir" , reunir_hlsl , todas , reunir_)

		&& kernel("Colmena gota lambda" , lambda_hlsl , todas , lambda_k_)

		&& kernel("Colmena gota desplazar" , desplazar_hlsl , todas , desplazar_)

		&& kernel("Colmena gota velocidad" , velocidad_hlsl , todas , velocidad_) ;

}

void ParticulasGota :: atar() {

	sembrar_b_ = gpu_atar(sembrar_ , { { "estado" , gpu_escritura(estado_[0]) } , { "calor" , gpu_escritura(calor_[0]) } , { "empuje" , gpu_escritura(empuje_) } , { "hogar" , gpu_escritura(hogar_) } }) ;

	limpiar_b_ = gpu_atar(limpiar_ , { { "cuentas" , gpu_escritura(cuentas_) } }) ;

	contar_b_ = gpu_atar(contar_ , { { "prevista" , gpu_lectura(prevista_) } , { "cuentas" , gpu_escritura(cuentas_) } , { "llegada" , gpu_escritura(llegada_) } }) ;

	prefijo_b_ = gpu_atar(prefijo_ , { { "cuentas" , gpu_lectura(cuentas_) } , { "inicio" , gpu_escritura(inicio_) } }) ;

	repartir_b_ = gpu_atar(repartir_ , { { "prevista" , gpu_lectura(prevista_) } , { "inicio" , gpu_lectura(inicio_) } , { "llegada" , gpu_lectura(llegada_) } , { "lista" , gpu_escritura(lista_) } }) ;

	ordenar_b_ = gpu_atar(ordenar_ , { { "inicio" , gpu_lectura(inicio_) } , { "cuentas" , gpu_lectura(cuentas_) } , { "lista" , gpu_escritura(lista_) } }) ;

	for (int k = 0 ; k < 2 ; k++) {

		const int otro = 1 - k ;

		medir_b_[k] = gpu_atar(medir_ , { { "estado" , gpu_lectura(estado_[k]) } , { "medida" , gpu_escritura(medida_) } }) ;

		predecir_b_[k] = gpu_atar(predecir_ , { { "estado" , gpu_escritura(estado_[k]) } , { "empuje" , gpu_lectura(empuje_) } , { "medida" , gpu_lectura(medida_) } , { "prevista" , gpu_escritura(prevista_) } , { "hogar" , gpu_lectura(hogar_) } }) ;

		reunir_b_[k] = gpu_atar(reunir_ , { { "lista" , gpu_lectura(lista_) } , { "prevista" , gpu_lectura(prevista_) } , { "estado" , gpu_lectura(estado_[k]) } , { "pos" , gpu_escritura(pos_[0]) } , { "partida" , gpu_escritura(partida_) } }) ;

		// la presión acaba en pos[iteraciones % 2]

		velocidad_b_[k] = gpu_atar(velocidad_ , { { "lista" , gpu_lectura(lista_) } , { "partida" , gpu_lectura(partida_) } , { "acabada" , gpu_lectura(pos_[desc_.iteraciones % 2]) } , { "inicio" , gpu_lectura(inicio_) } , { "cuentas" , gpu_lectura(cuentas_) } , { "ahora" , gpu_escritura(estado_[otro]) } , { "empuje" , gpu_escritura(empuje_) } }) ;

		lambda_b_[k] = gpu_atar(lambda_k_ , { { "pos" , gpu_lectura(pos_[k]) } , { "inicio" , gpu_lectura(inicio_) } , { "cuentas" , gpu_lectura(cuentas_) } , { "lambda" , gpu_escritura(lambda_) } }) ;

		desplazar_b_[k] = gpu_atar(desplazar_ , { { "pos" , gpu_lectura(pos_[k]) } , { "lambda" , gpu_lectura(lambda_) } , { "inicio" , gpu_lectura(inicio_) } , { "cuentas" , gpu_lectura(cuentas_) } , { "corregida" , gpu_escritura(pos_[otro]) } , { "lista" , gpu_lectura(lista_) } , { "hogar" , gpu_lectura(hogar_) } }) ;

	}

}

ParticulasGota :: Lecturas ParticulasGota :: lecturas() const {

	return { { estado_[0] , estado_[1] } , { calor_[0] , calor_[1] } , medida_ , inicio_ , cuentas_ , lista_ , hogar_ } ;

}

std :: vector<std :: string> ParticulasGota :: tramos() {

	return { "gota medir" , "gota predecir" , "gota vecinas" , "gota presion" , "gota velocidad" } ;

}

void ParticulasGota :: avanzar(IDeviceContext * ctx , Uint32 subpasos , Medidor * banco , std :: size_t primera) {

	if (!sembrado_) {

		gpu_lanzar(ctx , sembrar_ , sembrar_b_ , { estado_[0] , calor_[0] , empuje_ }) ;

		sembrado_ = true ;

	}

	{

		Tramo t(banco , primera , Etapa :: subir , gpu_.device , ctx) ;

		gpu_lanzar(ctx , medir_ , medir_b_[actual_] , { medida_ }) ;

	}

	// los subpasos que caben en lo que duró el fotograma : cada uno, siempre igual de largo.
	// Puede que ninguno, si la pantalla va más rápida que la simulación

	for (Uint32 s = 0 ; s < subpasos ; s++) { subpaso(ctx , banco , primera) ; }

}

// Un subpaso : predecir, buscar vecinas, presión y velocidad

void ParticulasGota :: subpaso(IDeviceContext * ctx , Medidor * banco , std :: size_t primera) {

	{

		Tramo t(banco , primera + 1 , Etapa :: subir , gpu_.device , ctx) ;

		gpu_lanzar(ctx , predecir_ , predecir_b_[actual_] , { estado_[actual_] , prevista_ }) ;

	}

	{

		Tramo t(banco , primera + 2 , Etapa :: subir , gpu_.device , ctx) ;

		gpu_lanzar(ctx , limpiar_ , limpiar_b_ , { cuentas_ }) ;

		gpu_lanzar(ctx , contar_ , contar_b_ , { cuentas_ , llegada_ }) ;

		gpu_lanzar(ctx , prefijo_ , prefijo_b_ , { inicio_ }) ;

		gpu_lanzar(ctx , repartir_ , repartir_b_ , { lista_ }) ;

		gpu_lanzar(ctx , ordenar_ , ordenar_b_ , { lista_ }) ;

		gpu_lanzar(ctx , reunir_ , reunir_b_[actual_] , { pos_[0] , partida_ }) ;

	}

	{

		Tramo t(banco , primera + 3 , Etapa :: subir , gpu_.device , ctx) ;

		int p = 0 ;

		for (Uint32 i = 0 ; i < desc_.iteraciones ; i++) {

			gpu_lanzar(ctx , lambda_k_ , lambda_b_[p] , { lambda_ }) ;

			gpu_lanzar(ctx , desplazar_ , desplazar_b_[p] , { pos_[1 - p] }) ;

			p = 1 - p ;

		}

	}

	{

		Tramo t(banco , primera + 4 , Etapa :: subir , gpu_.device , ctx) ;

		gpu_lanzar(ctx , velocidad_ , velocidad_b_[actual_] , { estado_[1 - actual_] , empuje_ }) ;

	}

	actual_ = 1 - actual_ ;

}

}  // namespace shd :: colmena
