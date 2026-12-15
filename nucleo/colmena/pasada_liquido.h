# pragma once

# include <array>

# include <memory>

# include <string>

# include "pasada.h"

# include "pasada_racimos.h"

namespace shd :: colmena {

// Los enlaces como un líquido (una burbuja alrededor de cada racimo, unida a sus
// vecinos por canales con cuellos). Es un campo de distancia : unión suave
// (smin polinómica) de una burbuja por racimo y un tubo por canal, evaluado en
// un quad que cubre la caja de la escena. El color se mezcla con el mismo factor
// de la smin : cada cuello pasa del color del canal al de la burbuja. La burbuja
// de cada racimo son sus celdas, crecidas lo que asoma su anillo : las lee del
// cbuffer de la pasada de los racimos

class PasadaLiquido : public Pasada {

public:

	// `racimos`, la pasada que rellena las celdas : no es suya, quien la crea la mantiene viva
	// mientras viva esta, y va después (se pinta encima, y su cbuffer se rellena al subir).
	// `con_rejilla` en false : la lista completa en cada píxel, para comparar lo que se pinta con y
	// sin rejilla

	explicit PasadaLiquido(const PasadaRacimos & racimos , bool con_rejilla = true) ;

	~PasadaLiquido() override ;

	bool preparar(const Gpu & gpu , const Fotograma & f , CamaraGpu & camara , std :: string & error) override ;

	void subir(Diligent :: IDeviceContext * ctx , const Fotograma & f) override ;

	void dibujar(Diligent :: IDeviceContext * ctx , const Fotograma & f) override ;

	const char * nombre() const override { return "liquido" ; }

private:

	struct Pipelines ;

	std :: unique_ptr<Pipelines> pipes_ ;

	LiquidoGpu liquido_{} ;

	const PasadaRacimos & racimos_ ;

	bool con_rejilla_ ;

	// el cbuffer de los racimos que tiene atado el pintado

	Diligent :: IBuffer * atado_ = nullptr ;

	// último campo `anillo` subido al cbuffer de GPU, para evitar subir `indices` sin usar si no cambió

	std :: array<float , 4> ultimo_anillo_{} ;

	// true si `ultimo_anillo_` ya está subido en el cbuffer actual de GPU

	bool anillo_subido_ = false ;

	bool hay_ = false ;

} ;

}  // namespace shd :: colmena
