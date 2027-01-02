#include <avro/DataFile.hh>
#include <iostream>
#include <vector>
struct Row { int32_t id; };
namespace avro {
template<> struct codec_traits<Row> {
    static void decode(Decoder& d, Row& r) { avro::decode(d, r.id); }
};
}
int main(int argc, char **argv) {
    for(int i=1;i<argc;i++) {
        avro::DataFileReader<Row> reader(argv[i]);
        Row r;
        std::cout << argv[i];
        while(reader.read(r)) std::cout << " " << r.id;
        std::cout << std::endl;
    }
}
