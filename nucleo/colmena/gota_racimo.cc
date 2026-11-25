# include "gota_racimo.h"

# include "Shader.h"

# include "computo.h"

# include "gota_deformacion.h"

# include "pipeline_comun.h"

using namespace Diligent ;

namespace shd :: colmena {

namespace {

// Un abanico de doce triángulos por celda (36 vértices): el centro y doce puntos alrededor, de 30
// en 30 grados, alternando el medio de cada lado (a la apotema) y cada esquina (al radio), un poco
// por fuera del hexágono para el suavizado del borde

constexpr const char * racimo_vs = R"(
cbuffer Camara { float4 transform; float4 caja; float4 extra; };
struct Salida { float4 Position : SV_POSITION; float2 Local : TEXCOORD0; };
void main(in uint vid : SV_VertexID, in uint celda : SV_InstanceID, out Salida o) {
  uint t = vid / 3u;
  uint k = vid % 3u;
  float apotema = hexagono.y * 0.5 + hexagono.x * 0.08;
  float2 local = float2(0.0, 0.0);
  if (k != 0u) {
    uint p = (t + k - 1u) % 12u;
    float a = float(p) * PI / 6.0;
    float radio = (p & 1u) != 0u ? apotema / 0.866025404 : apotema;
    local = radio * float2(cos(a), sin(a));
  }
  float4 par = celdas[celda >> 1];
  float2 reposo = ((celda & 1u) != 0u ? par.zw : par.xy) + local;
  // lo que se deforma con la gota, que en reposo baja a cero : se solidifica
  float2 w = centro.xy + (reposo + desplazamiento_en(reposo) * hexagono.w) * centro.z;
  float2 ndc = w * transform.xy + transform.zw;
  // Vulkan y GLES recorren la imagen importada desde bordes verticales opuestos.
  o.Position = float4(ndc.x, -ndc.y, 0.0, 1.0);
  o.Local = local;
})" ;

// El hexágono con la punta arriba y las esquinas redondeadas, en las coordenadas de reposo de su celda

constexpr const char * racimo_ps = R"(
struct Entrada { float4 Position : SV_POSITION; float2 Local : TEXCOORD0; };
float4 main(in Entrada i) : SV_TARGET {
  float d = hexagono_punta(i.Local, hexagono.y * 0.5 - hexagono.z) - hexagono.z;
  float cobertura = saturate(0.5 - d / max(fwidth(d), 1e-5));
  if (cobertura <= 0.0) discard;
  return float4(color.rgb, cobertura);
})" ;

}  // namespace

bool PinturaRacimo :: crear(const Gpu & gpu , IBuffer * camara , IBuffer * uniforme , const std :: string & hlsl , IBuffer * desplazamiento , std :: string & error) {

	RefCntAutoPtr<IShader> vs = gpu_compilar(gpu , { SHADER_TYPE_VERTEX , "Colmena racimo deformado VS" , hlsl + hlsl_deformacion() + racimo_vs }) ;

	RefCntAutoPtr<IShader> ps = gpu_compilar(gpu , { SHADER_TYPE_PIXEL , "Colmena racimo deformado PS" , hlsl + racimo_ps }) ;

	if (!vs || !ps) { return gpu_fallo(error , "No se pudieron compilar los shaders del racimo deformado") ; }

	GraphicsPipelineStateCreateInfo pso = gpu_pso_mezcla("Colmena racimo deformado") ;

	const ShaderResourceVariableDesc fijas[] = {

		{ SHADER_TYPE_VERTEX | SHADER_TYPE_PIXEL , "Camara" , SHADER_RESOURCE_VARIABLE_TYPE_STATIC } ,

		{ SHADER_TYPE_VERTEX | SHADER_TYPE_PIXEL , "Gota" , SHADER_RESOURCE_VARIABLE_TYPE_STATIC }

	} ;

	// el desplazamiento, una vez por binding : no cambia mientras viva la gota

	pso.PSODesc.ResourceLayout.DefaultVariableType = SHADER_RESOURCE_VARIABLE_TYPE_MUTABLE ;

	pso.PSODesc.ResourceLayout.Variables = fijas ;

	pso.PSODesc.ResourceLayout.NumVariables = 2 ;

	pso.pVS = vs ;

	pso.pPS = ps ;

	pso.PSODesc.ImmediateContextMask = gpu.mascara ;

	gpu.device->CreateGraphicsPipelineState(pso , &pipeline_) ;

	if (!pipeline_) { return gpu_fallo(error , "No se pudo crear el pipeline del racimo deformado") ; }

	gpu_fijar_variable(pipeline_ , "Camara" , camara) ;

	gpu_fijar_variable(pipeline_ , "Gota" , uniforme) ;

	pipeline_->CreateShaderResourceBinding(&binding_ , true) ;

	if (auto * v = binding_->GetVariableByName(SHADER_TYPE_VERTEX , "desp")) { v->Set(gpu_lectura(desplazamiento)) ; }

	return true ;

}

void PinturaRacimo :: dibujar(IDeviceContext * ctx , Uint32 celdas) {

	if (celdas == 0) { return ; }

	ctx->SetPipelineState(pipeline_) ;

	ctx->CommitShaderResources(binding_ , RESOURCE_STATE_TRANSITION_MODE_TRANSITION) ;

	DrawAttribs draw ;

	draw.NumVertices = 36 ;

	draw.NumInstances = celdas ;

	ctx->Draw(draw) ;

}

}  // namespace shd :: colmena
