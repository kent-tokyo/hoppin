require 'avro'
require 'json'
Dir['*.avro'].sort.each do |name|
  ids=[]
  error=nil
  begin
    Avro::DataFile.open(name,'r') do |reader|
      reader.each do |r|
        ids << r['id']
        raise 'unexpected extra rows' if ids.size>300
      end
    end
  rescue StandardError => e
    error=e.inspect
  end
  puts JSON.generate([name.chomp('.avro'),ids,error])
end
