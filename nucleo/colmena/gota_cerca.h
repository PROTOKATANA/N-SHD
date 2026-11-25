# pragma once

# include <cstddef>

# include <string>

# include <vector>

# include "Buffer.h"

# include "DeviceContext.h"

# include "RefCntAutoPtr.hpp"

# include "ShaderResourceBinding.h"

# include "computo.h"

# include "gpu.h"

# include "medidor.h"

namespace shd :: colmena {

// Lo lejos que queda la gota, en una rejilla que cubre su vista : lo que lee el líquido de los
// enlaces para que el anillo siga su forma (DistanciaGota). En nodos esto iba con el fluido de los
// canales (Navier-Stokes); aquí no hay fluido, y de los canales solo queda esto

class CercaGota {

public:

	// `campo`, el de la gota (CampoGota)

	bool crear(const Gpu & gpu , Diligent :: IBuffer * uniforme , const std :: string & hlsl , Diligent :: IBuffer * campo , std :: string & error) ;

	// Un paso por fotograma. Mide en `banco`, en `primera` y `primera` + 1

	void avanzar(Diligent :: IDeviceContext * ctx , Medidor * banco , std :: size_t primera) ;

	// Lo lejos que queda la gota, en radios : un float por celda, de lado_canal × lado_canal

	Diligent :: IBuffer * cerca() const { return cer_[0] ; }

	static std :: vector<std :: string> tramos() ;

private:

	Gpu gpu_ ;

	// lo cerca va por parejas

	Diligent :: RefCntAutoPtr<Diligent :: IBuffer> masc_ , cer_[2] ;

	Kernel mascara_k_ , cerca_k_ ;

	// si ya se calculó entera una vez : después, unas pocas celdas por fotograma

	bool calculada_ = false ;

	Diligent :: RefCntAutoPtr<Diligent :: IShaderResourceBinding> mascara_b_ , cerca_b_[2] ;

} ;

}  // namespace shd :: colmena
