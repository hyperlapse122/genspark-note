require 'json'

package = JSON.parse(File.read(File.join(__dir__, 'package.json')))

Pod::Spec.new do |s|
  s.name = 'NoteBle'
  s.version = package['version']
  s.summary = package['description']
  s.homepage = 'https://github.com/hyperlapse122/genspark-note'
  s.license = 'Apache-2.0'
  s.author = 'hyperlapse122'
  s.source = { :git => 'https://github.com/hyperlapse122/genspark-note.git', :tag => "v#{s.version}" }
  s.platform = :ios, '13.0'
  s.source_files = 'ios/*.{h,m}'
  s.public_header_files = 'ios/NoteBle.h'
  s.frameworks = 'CoreBluetooth', 'Security'
  s.dependency 'Lynx/Framework', '~> 4.3'
end
