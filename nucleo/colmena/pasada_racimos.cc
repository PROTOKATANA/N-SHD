# include "pasada_racimos.h"

# include <string>

# include <utility>

# include "PipelineState.h"

# include "RefCntAutoPtr.hpp"

# include "Shader.h"

# include "ShaderResourceBinding.h"

# include "computo.h"

# include "gpu.h"

# include "pipeline_comun.h"

using namespace Diligent ;

namespace shd :: colmena {

namespace {

constexpr const char * racimos_comun = R"(
cbuffer Camara { float4 transform; float4 caja; float4 extra; };
cbuffer Racimos {
  float4 forma;           // alto de una celda (de punta a punta), su ancho, el radio de sus esquinas, la apotema pegada
  float4 cuenta;          // celdas, racimos, 0, 0
  float4 colores[128];    // el de cada racimo : rgba
  uint4 racimos[128];     // la primera celda de cada racimo y cuántas
  float4 celdas[512];     // cada celda : su centro (x, y, mundo), su racimo, 0
  float4 lineales[512];   // cada celda : su deformación lineal, por filas
};
struct Salida { float4 Position : SV_POSITION; float2 Local : TEXCOORD0; nointerpolation float4 Color : COLOR0; };
)" ;

// Una caja por celda (una instancia), con un margen para el suavizado del borde, deformada con su
// celda : en Local va el punto sin deformar, y el hexágono se mide ahí. La deformación es lineal, así
// que lo interpolado es exacto, y fwidth sigue la escala de cada eje

constexpr const char * racimos_vs = R"(
void main(in uint vid : SV_VertexID, in uint celda : SV_InstanceID, out Salida o) {
  float2 esquinas[6] = { float2(-1,-1), float2(1,-1), float2(1,1),
                         float2(-1,-1), float2(1,1), float2(-1,1) };
  float4 c = celdas[celda];
  float2 local = esquinas[vid] * (float2(forma.y, forma.x) * 0.5 + 2.0);
  float4 l = lineales[celda];
  float2 w = c.xy + float2(dot(l.xy, local), dot(l.zw, local));
  float2 ndc = w * transform.xy + transform.zw;
  // Vulkan y GLES recorren la imagen importada desde bordes verticales opuestos.
  o.Position = float4(ndc.x, -ndc.y, 0.0, 1.0);
  o.Local = local;
  o.Color = colores[uint(c.z)];
})" ;

// El hexágono con la punta arriba, de la apotema dada, negativo dentro; con las esquinas
// redondeadas : el de la apotema menos el radio, crecido ese radio

constexpr const char * racimos_ps = R"(
float hexagono_punta(float2 p, float apotema) {
  const float3 k = float3(-0.866025404, 0.5, 0.577350269);
  p = abs(p.yx);
  p -= 2.0 * min(dot(k.xy, p), 0.0) * k.xy;
  p -= float2(clamp(p.x, -k.z * apotema, k.z * apotema), apotema);
  return length(p) * sign(p.y);
}
float4 main(in Salida i) : SV_TARGET {
  float d = hexagono_punta(i.Local, forma.y * 0.5 - forma.z) - forma.z;
  float cobertura = saturate(0.5 - d / max(fwidth(d), 1e-4));
  if (cobertura <= 0.0) discard;
  return float4(i.Color.rgb, cobertura);
})" ;

}  // namespace

// Pipeline y cbuffer de los racimos, en un dispositivo

struct PasadaRacimos :: Pipelines {

	IRenderDevice * device = nullptr ;

	RefCntAutoPtr<IPipelineState> pipeline ;

	RefCntAutoPtr<IShaderResourceBinding> binding ;

	RefCntAutoPtr<IBuffer> uniforme ;

	bool crear(const Gpu & gpu , IBuffer * camara , std :: string & error) {

		device = gpu.device ;

		RefCntAutoPtr<IShader> vs = gpu_compilar(gpu , { SHADER_TYPE_VERTEX , "Colmena racimos VS" , std :: string(racimos_comun) + racimos_vs }) ;

		RefCntAutoPtr<IShader> ps = gpu_compilar(gpu , { SHADER_TYPE_PIXEL , "Colmena racimos PS" , std :: string(racimos_comun) + racimos_ps }) ;

		if (!vs || !ps) { return gpu_fallo(error , "No se pudieron compilar los shaders de los racimos") ; }

		BufferDesc desc ;

		desc.Name = "Colmena racimos uniforms" ;

		desc.Size = sizeof(RacimosGpu) ;

		desc.Usage = USAGE_DEFAULT ;

		desc.BindFlags = BIND_UNIFORM_BUFFER ;

		desc.ImmediateContextMask = gpu.mascara ;

		gpu.device->CreateBuffer(desc , nullptr , &uniforme) ;

		if (!uniforme) { return gpu_fallo(error , "No se pudo crear el uniform de los racimos") ; }

		GraphicsPipelineStateCreateInfo pso = gpu_pso_mezcla("Colmena racimos") ;

		const ShaderResourceVariableDesc fijas[] = {

			{ SHADER_TYPE_VERTEX | SHADER_TYPE_PIXEL , "Camara" , SHADER_RESOURCE_VARIABLE_TYPE_STATIC } ,

			{ SHADER_TYPE_VERTEX | SHADER_TYPE_PIXEL , "Racimos" , SHADER_RESOURCE_VARIABLE_TYPE_STATIC }

		} ;

		pso.PSODesc.ResourceLayout.DefaultVariableType = SHADER_RESOURCE_VARIABLE_TYPE_STATIC ;

		pso.PSODesc.ResourceLayout.Variables = fijas ;

		pso.PSODesc.ResourceLayout.NumVariables = 2 ;

		pso.pVS = vs ;

		pso.pPS = ps ;

		pso.PSODesc.ImmediateContextMask = gpu.mascara ;

		gpu.device->CreateGraphicsPipelineState(pso , &pipeline) ;

		if (!pipeline) { return gpu_fallo(error , "No se pudo crear el pipeline de los racimos") ; }

		gpu_fijar_variable(pipeline , "Camara" , camara) ;

		gpu_fijar_variable(pipeline , "Racimos" , uniforme) ;

		pipeline->CreateShaderResourceBinding(&binding , true) ;

		return true ;

	}

} ;

PasadaRacimos :: PasadaRacimos(Reloj reloj) : reloj_(std :: move(reloj)) , estado_(estado_racimos()) {}

PasadaRacimos :: ~PasadaRacimos() = default ;

bool PasadaRacimos :: preparar(const Gpu & gpu , const Fotograma & f , CamaraGpu & , std :: string & error) {

	if (!pipes_ || pipes_->device != gpu.device) {

		auto nuevos = std :: make_unique<Pipelines>() ;

		if (!nuevos->crear(gpu , f.uniforme_camara , error)) { return false ; }

		pipes_ = std :: move(nuevos) ;

	}

	return true ;

}

IBuffer * PasadaRacimos :: uniforme() const { return pipes_ ? pipes_->uniforme.RawPtr() : nullptr ; }

void PasadaRacimos :: subir(IDeviceContext * ctx , const Fotograma & f) {

	// la gelatina avanza aquí, con el turno, no al preparar (quien integra puede preparar y no seguir)

	const rust :: Slice<const Nodo> nodos(f.nodos->data() , f.nodos->size()) ;

	hay_ = estado_->rellenar(f.escena , nodos , reloj_() , racimos_) ;

	// sin racimos, el líquido lee igual el cbuffer : ninguna celda

	if (!hay_) { racimos_.cuenta[0] = 0 ; }

	ctx->UpdateBuffer(pipes_->uniforme , 0 , sizeof(racimos_) , &racimos_ , RESOURCE_STATE_TRANSITION_MODE_TRANSITION) ;

}

void PasadaRacimos :: dibujar(IDeviceContext * ctx , const Fotograma &) {

	if (!hay_) { return ; }

	ctx->SetPipelineState(pipes_->pipeline) ;

	ctx->CommitShaderResources(pipes_->binding , RESOURCE_STATE_TRANSITION_MODE_TRANSITION) ;

	DrawAttribs draw ;

	draw.NumVertices = 6 ;

	draw.NumInstances = static_cast<Uint32>(racimos_.cuenta[0]) ;

	ctx->Draw(draw) ;

}

}  // namespace shd :: colmena
