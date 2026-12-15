# pragma once

# include <memory>

# include <string>

# include "pasada.h"

# include "reloj.h"

namespace shd :: colmena {

// Los racimos de hexágonos : las celdas de cada nodo, con la punta arriba y las esquinas
// redondeadas, del color de su nodo, como en la colmena de pestañas de CORTEX, deformadas con la
// gelatina de su racimo (motor/src/colmena/gelatina.rs), que se simula en la CPU al subir. Van
// encima del líquido, que los envuelve en su burbuja leyendo el mismo cbuffer (`uniforme`)

class PasadaRacimos : public Pasada {

public:

	explicit PasadaRacimos(Reloj reloj) ;

	~PasadaRacimos() override ;

	bool preparar(const Gpu & gpu , const Fotograma & f , CamaraGpu & camara , std :: string & error) override ;

	void subir(Diligent :: IDeviceContext * ctx , const Fotograma & f) override ;

	void dibujar(Diligent :: IDeviceContext * ctx , const Fotograma & f) override ;

	// la gelatina se mueve sola : tiembla y vuelve a su forma

	bool animada(const Escena & escena) const override { return escena.cuenta_nodos > 0 ; }

	const char * nombre() const override { return "racimos" ; }

	// El cbuffer «Racimos» (RacimosGpu), una vez preparada : las celdas deformadas de este fotograma,
	// tras subir

	Diligent :: IBuffer * uniforme() const ;

private:

	struct Pipelines ;

	std :: unique_ptr<Pipelines> pipes_ ;

	Reloj reloj_ ;

	rust :: Box<EstadoRacimos> estado_ ;

	RacimosGpu racimos_{} ;

	bool hay_ = false ;

} ;

}  // namespace shd :: colmena
