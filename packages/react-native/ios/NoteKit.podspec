require 'json'

Pod::Spec.new do |s|
  s.name = 'NoteKit'
  s.version = JSON.parse(File.read(File.join(__dir__, '..', 'package.json'))).fetch('version')
  s.summary = 'Shared Genspark Note protocol and audio code'
  s.homepage = 'https://github.com/hyperlapse122/genspark-note'
  s.license = { :type => 'MIT' }
  s.author = 'JPI Healthcare'
  s.source = { :git => 'https://github.com/hyperlapse122/genspark-note.git' }
  s.platform = :ios, '27.0'
  s.swift_version = '5.9'
  s.source_files = 'NoteKit/Sources/NoteKit/*.swift', 'NoteKitResources.swift'
  s.resource_bundles = { 'NoteKit' => ['NoteKit/Sources/NoteKit/Localizable.xcstrings'] }
end
